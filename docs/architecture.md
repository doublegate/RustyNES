# Architecture

**References:** `ref-docs/research-report.md` §Technical deep-dive,
§Architecture options, §Principal engineering challenges;
`ref-docs/nesdev-wiki-technical-report.md`; `docs/nesdev-hardware-emulation-checklist.md`.
The as-built scheduler is in [`scheduler.md`](scheduler.md); the feature-level
picture is in [`modern-features.md`](modern-features.md).

![RustyNES v3.8.0 architecture blueprint: one master clock (21.477272 MHz NTSC) divided by 12 for the 6502 CPU and by 4 for the 2C02 PPU; the system bus owns the PPU, the APU, the cartridge's mapper, the 2 KiB work RAM and the controllers, and the CPU borrows it for each instruction; the CPU and PPU memory maps; the accuracy figures and the release milestones up to v3.8.0](images/architecture/RustyNES_Arch-Blueprint_1-v2.png)

*The v3.8.0 blueprint of the chips, the system bus and the memory maps. Its source is
`images/src/RustyNES_Arch-Blueprint_1-v2.svg`; this copy sits under `docs/` because the
documentation site serves only that tree.*

## Purpose

This document fixes the high-level architectural decisions for RustyNES. Subsystem docs (`cpu-6502.md`, `ppu-2c02.md`, `apu-2a03.md`, `mappers.md`) take these as given and elaborate one chip each. The reader should leave this doc knowing the workspace shape, the scheduling model, the public boundaries, the threads, and the rejected alternatives. It describes v3.8.0.

The local Nesdev-derived report is the broad hardware source map; this document
only records architecture decisions that follow from it. When a behavior is
hardware-specific rather than architectural, keep the detailed rule in the
subsystem doc and add it to `docs/nesdev-hardware-emulation-checklist.md`.

## Decision: lockstep, at sub-cycle resolution

Per §Architecture options of the research report, three scheduling strategies were viable: (A) tight lockstep, (B) catch-up at CPU-instruction granularity, (C) hybrid. **Option A was selected**, and is what ships:

- The goal is cycle accuracy; lockstep is the only model that makes mid-instruction PPU events (sprite-zero hit, mid-scanline scroll writes, the MMC3 IRQ at its dot) correct without per-quirk patches.
- Mesen2 and ares, the two leading accuracy-first emulators, are described as lockstep designs; this puts the design on an axis they have validated.
- The cost is acceptable: about 4 ms a frame on a 2020 desktop, a quarter of an NTSC frame (`docs/performance.md`, "Where it stands"). The design-phase target of ≤ 2 ms was not met and is not pursued at the cost of accuracy.

Until v2.0.0 the lockstep was one PPU dot at a time with the CPU on every third
dot. Since v2.0.0 "Timebase" (ADR 0029) it is one master clock: each CPU cycle is
a real bus access split in two, and the PPU is caught up to the master clock at
both halves ([Scheduling model](#scheduling-model)).

Rejected: catch-up sacrifices sub-cycle PPU edge cases that the project exists to model. Hybrid doubles the scheduler surface area.

## Workspace shape

The workspace has 21 crates (`cargo metadata --no-deps`); a 22nd,
`rustynes-cosim`, sits outside it on purpose. The chip crates and the core are
the deterministic emulation foundation; every other crate is a host, a platform
or a tool layered on it, and none of them changes the core's output.

![Blueprint of the layers: the chip crates (cpu, ppu, apu, mappers; no_std), the core, the tools (script, netplay, probe, gamedb, mcp, dap), the hosts (frontend, libretro, mobile with android and ios) and the platforms (Windows, macOS, Linux; the browser; RetroArch; Android; iOS and iPadOS), with the MiSTer FPGA core beside the stack, checked against golden traces from rustynes-cosim and not built from the Rust code](images/architecture/layers-blueprint.png)

<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/crates-dark.svg"><img src="images/modern-features/crates-light.svg" alt="The RustyNES v3.8.0 crate graph: hosts on the left (frontend, libretro, mobile, android, ios), the headless tools in the middle (script, mcp, dap, probe, netplay, gamedb, test-harness), the no_std chip stack on the right (core depending on cpu, ppu, apu and mappers; mappers on apu); rustynes-cosim outside the workspace; each arrow points to a dependency"></picture>

| Crate | What it is | Depends on (workspace) | `no_std` | `unsafe` |
| --- | --- | --- | --- | --- |
| `rustynes-cpu` | The 2A03's 6502 core: instructions, interrupts, the two cycle halves | none | yes | forbidden |
| `rustynes-ppu` | The 2C02 (and the RGB PPUs): rendering, registers, `PpuBus` trait | none | yes | forbidden |
| `rustynes-apu` | The 2A03's five channels, the mixer and filters, and the VRC7 (OPLL) and EPSM (YMF288) synthesis | none | yes | forbidden |
| `rustynes-mappers` | Cartridge parsing (iNES, NES 2.0, UNIF), the `Mapper` trait and 265 mapper families, FDS | `apu` | yes | forbidden |
| `rustynes-core` | `Nes`: the bus, the scheduler, save states, movies, rewind, region and hardware options | `cpu`, `ppu`, `apu`, `mappers` | yes (`std` is a default feature) | forbidden |
| `rustynes-gfx-shaders` | Shared WGSL presentation shaders | none | yes | none |
| `rustynes-hdpack` | HD-pack loading and compositing | `ppu` | no | none |
| `rustynes-cheevos` | RetroAchievements: the FFI over the vendored `rcheevos` | none | no | yes (FFI) |
| `rustynes-ra` | RetroAchievements session state shared by the desktop and mobile hosts | `cheevos` | no | none |
| `rustynes-script` | Sandboxed Lua 5.4 (mlua native, piccolo in the browser) | `core` | no | one block, behind `lua-debug` (ADR 0052) |
| `rustynes-netplay` | Rollback sessions, UDP and WebRTC transports, signalling, the edge spectate client | `core` | no | forbidden |
| `rustynes-probe` | The divergence probe and the analysis tools' engine | `core` | no | none |
| `rustynes-gamedb` | The CRC-keyed per-game database (a table vendored from TetaNES, attributed in `NOTICE`) | `core` | no | none |
| `rustynes-mcp` | The MCP server over the headless core (ADR 0048) | `core`, `script` | no | none |
| `rustynes-dap` | The source-level debugger: DAP and a GDB stub (ADR 0049) | `core`, `script` | no | none |
| `rustynes-test-harness` | Test-ROM runners, goldens and the audits | `core` | no | none |
| `rustynes-frontend` | The `rustynes` binary (desktop and browser): winit, wgpu, cpal, egui | `core`, `cheevos`, `gamedb`, `gfx-shaders`, `hdpack`, `netplay`, `probe`, `ra`, `script` | no | yes (platform glue) |
| `rustynes-libretro` | The libretro core for RetroArch | `core`, `gamedb` | no | yes (C ABI) |
| `rustynes-mobile` | The UniFFI bridge shared by the Android and iOS apps (ADR 0024) | `core`, `gamedb`, `hdpack`, `netplay`, `ra`, `script` | no | none |
| `rustynes-android` | Android platform glue (JNI) | `mobile`, `gfx-shaders` | no | yes (JNI) |
| `rustynes-ios` | iOS platform glue (C ABI for the Swift app, ADR 0026) | `mobile`, `gfx-shaders` | no | yes (C ABI) |
| `rustynes-cosim` | Outside the workspace: golden export and a C ABI for the MiSTer core's Verilator testbench (ADR 0037) | `core` (with trace features) | no | yes (C ABI) |

"forbidden" means the crate root has `#![forbid(unsafe_code)]`; "none" means no
`unsafe` appears in its source. The `unsafe` column is what the source holds at
v3.8.0; every block carries a `// SAFETY:` comment. (The contributor rules in
`AGENTS.md` and `CONTRIBUTING.md` name the frontend, the cheevos FFI and the
script crate's one block; the libretro, Android, iOS and cosim crates are FFI
boundaries of the same kind.)

`rustynes-core` re-exports the chip crates (`rustynes_core::rustynes_cpu` and the
others), so hosts depend on `rustynes-core` alone. `rustynes-cosim` is outside
the workspace because it turns on trace features of `rustynes-core`, and cargo
unifies features across a workspace build: as a member it would make the test
battery validate an instrumented scheduler no user runs.

### Why split this way

- **The chips stand alone** so each can be fuzzed and benchmarked in isolation, and so adding a mapper touches no CPU, PPU or APU code (it implements a trait). The PPU reaches CHR and nametables through its own `PpuBus` trait, which the core implements over the mapper.
- **The core is `no_std` + `alloc`** so it compiles for a microcontroller target (`thumbv7em-none-eabihf`, checked in CI) and keeps wgpu out of the test harness.
- **Tools are crates over the headless core** (script, mcp, dap, probe, netplay), so the desktop app, the libretro core, the mobile apps and the command-line tools share one implementation.

Per the TetaNES postmortem (`ref-docs/research-report.md` §State of the art), splitting the bus from the CPU was the most consequential mistake to avoid: the bus owns the PPU, APU, mapper, controllers and WRAM, and the CPU borrows the bus.

## Ownership

<!-- Diagram source: images/architecture/ownership.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/architecture/ownership-dark.svg"><img src="images/architecture/ownership-light.svg" alt="Ownership: Nes owns the Cpu (registers, master_clock) and the SystemBus (cycle counter, open bus, DMA engine); the SystemBus owns the Ppu, the Apu, the Box&lt;dyn Mapper&gt; (cartridge, PRG/CHR, IRQ counters), the 2 KiB work RAM and the controllers and expansion devices. The Cpu borrows &amp;mut SystemBus for each instruction; the Ppu reaches the mapper through PpuBus for CHR, nametables and the A12, scanline and vblank hooks"></picture>

![Blueprint of the SystemBus: the Cpu chip borrowing the bus for each instruction; the bus holding the cycle counter, the open-bus latch and the DMA engine and owning the PPU, APU, mapper, 2 KiB work RAM and controllers; /NMI from the PPU and IRQ from the APU and mapper back to the CPU; the CPU address decode table; and the PPU's own bus to CHR and nametables through the mapper, with the A12, scanline-start and vblank hooks](images/architecture/bus-blueprint.png)

`Nes` owns the CPU and the bus; the bus owns everything else that is mutable. The
CPU never holds a reference to a chip: it borrows the bus per instruction
(`Cpu::step(&mut bus)`), and the PPU reaches the cartridge only through the
`PpuBus` adapter the bus builds for each catch-up. Mapper IRQ logic lives in the
mapper; the bus and the PPU deliver the clocks (`scheduler.md`,
[Where mapper IRQs are clocked](scheduler.md#where-mapper-irqs-are-clocked)).
`rustynes_mappers::parse` returns `(Cartridge, Box<dyn Mapper>)`: the metadata
is cheap to clone for the save-state path and the debugger, and the mapper is
live state owned only by the bus (`docs/mappers.md` §Interfaces).

## Scheduling model

One master clock (`Cpu::master_clock`), divided per region (NTSC 12 per CPU
cycle and 4 per PPU dot; PAL 16 and 5; Dendy 15 and 5). Each CPU cycle is a real
bus access, split around the access by `Cpu::start_cycle` / `Cpu::end_cycle`;
the PPU is caught up to `master_clock - PPU_OFFSET` at both halves
(`Bus::run_ppu_to`), so the CPU access lands between the two catch-ups,
mirroring Mesen2's `StartCpuCycle → Read → EndCpuCycle` split (the CPU crate's
Mesen2 attribution is in `docs/originality-and-provenance.md` §1). `SystemBus::cycle` is the one cycle counter. DMA is one
per-cycle engine. The full walkthrough, with timing diagrams, is in
[`scheduler.md`](scheduler.md): [the master clock](scheduler.md#the-master-clock),
[one CPU cycle](scheduler.md#one-cpu-cycle), [the DMA engine](scheduler.md#the-dma-engine)
and [a frame](scheduler.md#a-frame). The pre-v2.0.0 dot-lockstep design is kept
under [History](#history).

### Per-memory-access fanout

When the CPU reads or writes, the bus decodes the address. Because the PPU was
caught up before the access, nothing needs to be re-synced inside the decode.

| CPU address | Goes to |
| --- | --- |
| `$0000-$1FFF` | 2 KiB work RAM, mirrored |
| `$2000-$3FFF` | PPU registers, mirrored every 8 bytes |
| `$4000-$4013`, `$4015`, `$4017` (write) | APU |
| `$4014` | OAM DMA (the unified DMA engine) |
| `$4016`, `$4017` (read) | controllers and expansion devices |
| `$4020-$FFFF` | the cartridge (mapper registers, PRG-RAM, PRG-ROM) |

Open-bus state belongs to the device that drives the bus: CPU-level open bus, the
PPU's I/O latch, `$4015`, controller reads and mapper bus conflicts are related but
not interchangeable, and each is modelled where it lives.

## Public API surface

`rustynes-core` is the embedding surface; the full list is in its rustdoc
(`cargo doc -p rustynes-core --open`). The parts a host uses:

| Area | API |
| --- | --- |
| Construction | `Nes::from_rom(&[u8])`, `Nes::from_disk(disk, bios)` (FDS), `Nes::from_nsf(&[u8])`, each with a `*_with_sample_rate` form; errors are `rustynes_mappers::RomError` |
| Running | `Nes::run_frame() -> &[u8]` (RGBA), `step_instruction()`, `framebuffer()`, `index_framebuffer()` (pre-palette), `drain_audio()` / `drain_audio_into(&mut [f32])` |
| Input | `Nes::set_buttons(port, Buttons)` (ports 0-3, Four Score), the expansion devices in `input_device` |
| Console | `reset()` (the Reset button, per console model), `power_cycle()`, `ConsoleModel`, `PowerOnConfig`, the hardware options (`hardware_options`) |
| Save states | `Nes::snapshot() -> Vec<u8>`, `Nes::restore(&[u8]) -> Result<(), SnapshotError>`; the format pieces in `save_state` (sections, header, `FORMAT_VERSION`) |
| Rewind | `RewindRing`, `ZwinderStateManager` |
| Movies | `Movie`, `MovieRecorder`, `MoviePlayer`, `FrameInput`, `StartPoint`, attestation (`Attestation`), `diff_input_ranges`; `movie_interop` (`.fm2`, `.bk2`) and `legacy_movie` (`.fcm`, `.fmv`, `.mc2`, `.vmv`) |
| Vs. DualSystem | `VsDualSystem` |
| Debugging | `debug` (breakpoints, events, traces) and the trace and access hooks behind the `debug-hooks` feature; `profiler` |
| Tools | `speedrun` (the memory-export interface), `stems`, `nsf_rip`, `genie` |

Netplay is in `rustynes-netplay` (`RollbackSession`, `SessionConfig`, the
transports and `EdgeSpectator`), scripting in `rustynes-script`. The chip crates
expose richer types for tests and the debugger, reachable through the core's
re-exports.

## States, movies, netplay and the epoch

![Blueprint of the data paths: EMULATION_EPOCH = 15 since v3.8.2 and when it rises; a save state as tagged sections with format version 3, refused with a reason when it cannot be read and not tied to the epoch; a movie (.rnm format 10) recording the epoch, the hardware options and every frame's input, its playback refusing another epoch; netplay (protocol 10, RN10) comparing epoch and options at the handshake before rollback; and a ghost race, which checks a RAM hash every 30 frames instead of refusing](images/architecture/datapaths-blueprint.png)

The emulation epoch (`EMULATION_EPOCH`, 15 in v3.8.2, 16 since v3.8.3; ADR 0045) guards everything
that replays input: movie playback and netplay refuse another epoch with the
reason, and a ghost race checks instead (ADR 0053). Save states carry their own
format version (`save_state::FORMAT_VERSION`, 3) and are not tied to the epoch.
The drawings on this page were made by the agy CLI as SVG from fact sheets
written from the code and `cargo metadata` (`images/architecture/src/`), every
label checked against them.

## Module boundaries and key invariants

- **The CPU never touches the PPU or APU directly.** Always through the bus, which has caught them up.
- **The PPU owns its 2 KiB VRAM and OAM**, and reads CHR and nametables through `PpuBus`; nametable mirroring is the mapper's (the bus adds the second 2 KiB for four-screen boards).
- **The APU has no bus trait.** The bus runs the DMC's sample fetch inside the DMA engine and hands the byte back.
- **Mappers see two buses**: the CPU bus (`$4020-$FFFF`) and the PPU bus (CHR, nametables), plus the A12, scanline, vblank and per-cycle hooks for their IRQ counters.
- **A frame is complete** when the PPU's pre-render line wraps to line 0 (or at the NTSC odd-frame skip); `Nes::run_frame` returns then. The host consumes the framebuffer only when one is complete.
- **Region timing is data, not a build-time fork.** NTSC, PAL and Dendy differ in dividers, frame length, PPU write-mask duration and frame-counter cadence; the chips receive region-derived constants.
- **Determinism is a hard contract.** Same seed, ROM, input and hardware options give bit-identical frames and audio. Nothing in the core reads the wall clock, an OS random source or thread timing; run-ahead and netplay rate control live in the frontend. Anything that moves a frame, a sample or a bus cycle against the last release raises the emulation epoch (ADR 0045).

## Concurrency model

The core is single-threaded and owned by one host thread at a time.

![Blueprint of RustyNES at run time: the window, emulation and audio-callback threads of the desktop process, SharedInput, the lock-free sample ring and the EmuHandle mutex; inside the emulator, Nes owning the Cpu and the SystemBus, which owns the PPU, APU, mapper, work RAM and controllers; outside, the netplay peer and the hosted service; and the crates by tier](images/architecture/architecture-blueprint.png)

*Blueprint drawn as SVG by the agy CLI from a fact sheet written from the code
(`images/architecture/src/`), every label checked against it.*

<!-- Diagram source: images/architecture/concurrency.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/architecture/concurrency-dark.svg"><img src="images/architecture/concurrency-light.svg" alt="Threads: the emulation thread (pacing, run-ahead, Nes::run_frame) locks the EmuHandle, Arc&lt;Mutex&lt;EmuCore&gt;&gt;, for each frame it produces, sends an EmuFrame event to the window thread and pushes samples into a lock-free SPSC ring read by the cpal audio callback. The window thread (winit: events, egui, wgpu present, netplay, RetroAchievements) takes a brief lock for input, commands and the framebuffer copy, talks UDP or WebRTC to a netplay peer, and exchanges messages by channel with the worker threads netplay-signal, netplay-edge and ra-http, which speak HTTPS or WebSocket to the hosted service (lobby, TURN, spectate, challenges, RA proxy)"></picture>

- **Desktop.** With the default `emu-thread` feature, frames are produced on a
  dedicated emulation thread that owns pacing, run-ahead and the audio producer
  (`emu_thread.rs`). The window thread runs winit, egui and the wgpu present. The
  one synchronization point is `EmuHandle`, an `Arc<Mutex<EmuCore>>`: the
  emulation thread holds it for each produce, the window thread briefly for input
  commands, the framebuffer copy and command handling. The mutex is not
  reentrant, so a guard never spans a call into another locking helper.
- **The hand-over (#799, v3.8.0).** std's mutex is not fair, and the emulation
  thread re-locked at once whenever no pacing sleep came between frames, so in
  fast-forward the window could wait up to 20 s for a lock. `EmuHandle::lock`
  now counts waiting threads, and the emulation thread yields (50 µs steps, 5 ms
  at most) at the top of a turn while one waits
  (`docs/performance.md`, the #799 record).
- **The egui rule.** Never hold the emulator lock inside the egui closure: the
  window thread copies what a panel needs, releases the lock, then builds the
  frame (`docs/frontend.md`).
- **Netplay and RetroAchievements drive the core from the window thread; their
  server traffic does not run there.** While a netplay session runs, the
  emulation thread is paused (`EmuControl::set_netplay_paused`), so only one
  thread drives the core, and the window thread owns the peer's UDP socket;
  `rc_client` is single-threaded, so the window thread drives it for each
  published frame (`emu_thread.rs`, the module notes). Their HTTPS and
  WebSocket traffic, to the hosted service and RetroAchievements, runs on
  worker threads that the window thread reaches by channel:
  `netplay-signal` (the lobby's signalling, `signaling_client.rs`),
  `netplay-edge` (the spectate relay, `edge_client.rs`), `ra-http` (every
  `rc_client` server call, `rustynes-cheevos/src/http.rs`) and `ra-badge` (the
  achievement badge images, `debugger/badge_cache.rs`); the window thread
  polls their channels rather than waiting on those servers. The ghost
  race's same-seed and daily challenges are fetched on a `rustynes-race`
  worker (`app/race_ops.rs`). The desktop app asks the hosted service for no
  TURN credentials (the browser build fetches them with the page's `fetch`,
  the mobile bridge with `rustynes_netplay::hosted::fetch_ice`).
- **The search for a player's character** (v3.8.2, desktop). "Find my character"
  replays a recording on a `rustynes-find` thread (`race/find.rs`) with one to three
  helper threads, each with a console of its own. None of them holds the emulator lock
  or can reach the running game, and the answer does not depend on which is done first.
  "Mark my character" plays the recording and works out the clicks on such a thread too,
  with no helpers.
- **Audio.** cpal's callback runs on its own thread and reads a lock-free
  single-producer, single-consumer ring the emulation thread fills; it never
  takes the emulator lock.
- **Browser.** WebAssembly runs on one thread: the same `EmuHandle` never
  contends, and the frame loop is driven by the browser's event loop.
- **libretro and mobile.** The host (RetroArch, the Android or iOS app) calls the
  core from its own thread through the libretro API or the UniFFI bridge.

## State invariants

What the scheduler keeps true after every CPU cycle half. The counter rule is
pinned by `one_clock_invariants` (the residue stays zero); the clock rules follow
from `Cpu::start_cycle` / `end_cycle` and `Bus::run_ppu_to` and are exercised by
the scheduler tests in `rustynes-core`:

- `Cpu::master_clock` only moves forward, by the region's split for the access
  kind (or the overclocked cycle length).
- After each catch-up the PPU is at most one dot behind `master_clock -
  PPU_OFFSET`, never ahead of it.
- `SystemBus::cycle` advances by exactly one per CPU cycle, DMA cycles included,
  and `Cpu::cycles` equals it (the harness pins the residue at zero).
- The APU and the mappers' per-cycle counters advance once per stock CPU cycle,
  also when overclocked.
- The framebuffer is written only during dots 1-256 of lines 0-239.
- A snapshot taken and restored at any instruction boundary gives the same
  frames and samples as an uninterrupted run (the snapshot schema audit and the
  round-trip tests).

## Open questions

- **Mapper dispatch.** The mapper is a `Box<dyn Mapper>`. The mapper-dispatch
  benches put even the dearest mapper well under 1% of a frame, so a
  monomorphized enum has not been needed (`docs/performance.md`).
- **`no_std` boundary** *(resolved)*. The chip stack (`rustynes-cpu`,
  `rustynes-ppu`, `rustynes-apu`, `rustynes-mappers`, `rustynes-core`) is
  `#![no_std]` + `extern crate alloc;`. The CI `no_std_check` job builds it for
  `thumbv7em-none-eabihf`:

  ```bash
  cargo build -p rustynes-core --target thumbv7em-none-eabihf --no-default-features
  ```

  `rustynes-core`'s `default = ["std"]` feature propagates `std` to `lz4_flex`,
  `sha2`, `thiserror` and `rustynes-apu`, so desktop builds are unchanged. With
  `--no-default-features`, `rustynes-apu::mixer`'s `f32::exp` goes through
  `libm::expf` (filter-coefficient set-up only, not the per-sample path;
  bit-identical for the inputs used). `rustynes-apu`'s `std` feature is opt-in
  rather than defaulted, so workspace feature unification does not re-enable
  `std` when `rustynes-frontend` is also built.
- **Save-state format stability** *(decided)*. Tagged sections per chip, each
  with a version, a header with the format version, and refusal with a reason
  when a state cannot be read. Format breaks are rare and announced (v2.0.0,
  v2.9.8, v3.0.0; `docs/agents/release-line.md`).

## History

Kept as history. Until v2.0.0 the core ticked one PPU dot at a time:

```rust
Nes::run_frame() {
    while !self.frame_complete {
        self.tick_one_dot();
    }
}

Nes::tick_one_dot() {
    self.ppu.tick(&mut self.cart);          // always advances 1 dot
    if self.ppu.tick_count % 3 == self.cpu_phase_offset {
        self.cpu.tick(&mut self.bus);       // advances 1 CPU cycle
        self.apu.maybe_tick();              // every other CPU cycle
    }
    if let Some(req) = self.dma_controller.tick() {
        self.cpu.honor_halt(req);
    }
}
```

The PPU dot was the master clock (NTSC 5.369318 MHz, PAL and Dendy 5.320342 MHz);
`cpu_phase_offset` stood for a random initial CPU/PPU alignment, re-rolled from a
seeded RNG at power-on. The invariants were stated per `tick_one_dot` (the PPU
tick count rising by one, the CPU cycle count by 0 or 1). The public API sketch
of that time had `save_state()` / `load_state()` and a 16-crate workspace; the
shipping API has been `snapshot()` / `restore()` throughout the v1.x and later
lines. Until v3.8.0 this page carried a banner saying its workspace list and API
sketch predated the v1.x releases; both are rewritten above.
