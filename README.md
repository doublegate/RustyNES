# RustyNES

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/RustyNES_Icon_Pack/branding/rustynes-banner-1500x500-light.png">
    <img src="assets/RustyNES_Icon_Pack/branding/rustynes-banner-1500x500.png" alt="RustyNES banner: Precise. Pure. Powerful." width="800">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/doublegate/RustyNES/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://github.com/doublegate/RustyNES/actions/workflows/ci.yml/badge.svg?branch=main&event=push" alt="CI (main)"></a> <a href="#license"><img src="https://img.shields.io/badge/license-GPL--3.0--only-blue.svg" alt="License: GPL-3.0-only"></a> <a href="https://github.com/doublegate/RustyNES/releases"><img src="https://img.shields.io/badge/version-v3.8.0-blue.svg" alt="Version"></a> <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/rust-1.100.1-orange.svg" alt="Rust: 1.100.1"></a><br>
  <a href="#accuracy"><img src="https://img.shields.io/badge/AccuracyCoin-100%25%20(147%2F147)-brightgreen.svg" alt="AccuracyCoin"></a> <a href="#accuracy"><img src="https://img.shields.io/badge/nestest-0--diff-brightgreen.svg" alt="nestest"></a> <a href="docs/mappers.md"><img src="https://img.shields.io/badge/mapper%20families-265-informational.svg" alt="Mapper families"></a> <a href="https://doublegate.github.io/RustyNES/"><img src="https://img.shields.io/badge/play-in%20browser-success.svg" alt="Try in browser"></a><br>
  <a href="#platforms"><img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS%20%7C%20Web%20%7C%20Android%20%7C%20iOS%20%7C%20RetroArch-lightgrey.svg" alt="Platform"></a>
</p>

**RustyNES is a cycle-accurate Nintendo Entertainment System emulator written in
pure Rust.** It aims at the Mesen2 / higan / ares accuracy bar: one master clock,
every CPU cycle a real bus access, and the PPU caught up to each half of it, so a
sprite-zero hit, a mid-scanline scroll write or an MMC3 IRQ lands on the exact dot
without a per-game patch. It passes **AccuracyCoin 147/147** and matches the
Nintendulator `nestest` log with **zero diff**.

Around that core sits a complete, [modern platform](docs/modern-features.md): 265 mapper families, the
Famicom Disk System, Vs. System and PlayChoice-10 arcade boards, rollback
netplay, RetroAchievements, a TAStudio piano-roll editor, a Mesen2-class
debugger, HD packs, a shader stack, and native apps for desktop, the browser,
Android, iOS and RetroArch, all on one bit-deterministic core.

**[Play it in your browser](https://doublegate.github.io/RustyNES/)**, no
install required.

> **Development note: AI-assisted.** RustyNES is built with LLM tooling under a
> human-directed, test-driven workflow, with public test ROMs as the oracle. See
> [`docs/originality-and-provenance.md`](docs/originality-and-provenance.md) for
> what that means for originality and licensing. The accuracy claims are meant to
> be *checked* by running the public suites, not taken on faith. A comparison to
> another emulator is a comparison, not a claim of being better.

<p align="center">
  <img src="screenshots/showcase.png" alt="A grid of commercial NES titles running on RustyNES: Donkey Kong, Excitebike, Super Mario Bros., Kid Icarus, Castlevania, Contra, Mega Man, and Mike Tyson's Punch-Out!!" width="800">
</p>

---

## Contents

- [Highlights](#highlights)
- [Quick start](#quick-start)
- [Features](#features)
- [Controls](#controls)
- [Accuracy](#accuracy)
- [Platforms](#platforms)
- [Architecture](#architecture)
- [Documentation](#documentation)
- [Current release](#current-release)
- [Roadmap](#roadmap)
- [The MiSTer core](#the-mister-core)
- [Contributing](#contributing)
- [License](#license)
- [Acknowledgments](#acknowledgments)

---

## Highlights

| | |
| --- | --- |
| **Cycle-accurate** | CPU, PPU and APU on one master clock: AccuracyCoin 147/147, `nestest` 0-diff, blargg's CPU, APU and PAL suites |
| **265 mapper families** | NROM through MMC5, the whole VRC line, Sunsoft FME-7, Namco 163, Taito, J.Y. Company, the MMC3 and MMC1 multicarts, Waixing and Nanjing boards, homebrew flash boards with working saves, and a UNIF (`.unf`) loader. Each is classified Core, Curated or BestEffort by the evidence behind it |
| **Famicom Disk System** | Real-BIOS boot, writable disks, side swapping, a timed disk-head model and 2C33 wavetable audio |
| **Vs. / PlayChoice-10** | Arcade boards in true 2C03 / 2C04 / 2C05 RGB, the cabinet's 2 KiB of RAM for every game, per-game DIP presets, and Vs. DualSystem two-screen cabinets that share their RAM one CPU at a time |
| **Rollback netplay** | GGPO-style, up to four players over UDP or browser WebRTC, with room codes, TURN traversal, spectators who can join mid-match through the hosted relay, and an opt-in report of where a desync began; peers must match on ROM, emulation options and emulation epoch, so a session cannot silently diverge, and a mismatch is refused with its reason |
| **RetroAchievements** | Achievements, leaderboards, rich presence and hardcore mode through the `rcheevos` library |
| **TAStudio** | A piano-roll TAS editor with a greenzone, markers and a named branch tree whose timelines can be compared and merged, plus `.fm2` / `.bk2` / `.fcm` / `.fmv` / `.vmv` import |
| **Ghost racing** (v3.8.0) | Race a recorded run beside yours, frame for frame, with no network; same-seed challenges as files, and daily challenges and shared races through our online service, if you turn it on |
| **Homebrew tools** | `rustynes hazards` finds a read that depends on how the console powered on; `rustynes test-rom` and a GitHub Action check a ROM with Lua and approved pictures and sound |
| **Debugger** | Conditional breakpoints, watchpoints, a hex editor, RAM search, a callstack, DMC and controller-port views, an opt-in guest 6502 profiler, `.dbg` source maps, editable palette, nametable, CHR and OAM, and live PRG/CHR-ROM edits recorded as a BPS patch |
| **Video and audio** | NTSC composite filtering (with an optional board-level output stage), a CRT shader stack, HD packs with OGG audio, `.pal` palettes, a generated NTSC palette, TV decoder-matrix palette presets, and an NSF / NSFe player that follows the format's page (expansion chips, the header's play speed, PAL tunes) |
| **Save states, rewind, run-ahead** | All on the deterministic snapshot path. A movie records the options it was made with (console model, chip revisions, power-on state and more) and the emulation epoch, so a replay is bit-identical whatever the player's settings, and a movie from a version that emulates differently is refused rather than replayed wrong |
| **Lua scripting** | A sandboxed Lua 5.4 engine with memory access, callbacks, an HUD and a TAStudio API |
| **Everywhere** | Linux, macOS and Windows binaries, a WebAssembly build, Android and iOS apps, and a libretro core for RetroArch |

---

<img src="assets/RustyNES_Icon_Pack/transparent/icon/rustynes-icon-transparent-256.png" alt="RustyNES icon: an NES cartridge with an RN monogram" width="150">

**Precise. Pure. Powerful.**

## Quick start

### Download

Pre-built binaries for every release are on the
[Releases page](https://github.com/doublegate/RustyNES/releases): Linux `x86_64`,
macOS (Apple silicon) and Windows `x86_64`. They are the full native build:
RetroAchievements, Lua scripting, HD packs, A/V recording (with `ffmpeg` on
your `PATH`) and the debugger telemetry are all included.

```bash
# Linux / macOS
tar xf rustynes-<tag>-<target>.tar.gz && ./rustynes path/to/rom.nes
# Windows (PowerShell)
Expand-Archive rustynes-<tag>-x86_64-pc-windows-msvc.zip; .\rustynes.exe path\to\rom.nes
```

Launch it without a ROM (from a terminal or from the Linux archive's desktop
entry) and it opens the empty window; use **F12**, the File menu, or drag and
drop a `.nes`, `.fds`, `.unf` or `.zip` onto it. (Before v3.7.2 a bare launch
printed the help and exited, so the desktop entry failed to start.) The macOS archive also holds
a `RustyNES.app`, signed ad hoc rather than notarized: allow it once in System
Settings > Privacy & Security, or run
`xattr -dr com.apple.quarantine RustyNES.app`.

### Build from source

You need **Rust 1.100.1** (pinned in `rust-toolchain.toml`; [rustup](https://rustup.rs)
installs it) and Git.

```bash
git clone https://github.com/doublegate/RustyNES.git
cd RustyNES
cargo run --release -p rustynes-frontend -- path/to/rom.nes
cargo run --release -p rustynes-frontend    # no ROM: opens the empty window

# Everything native at once: RetroAchievements, Lua, host IPC, HD packs,
# debugger telemetry and A/V recording.
cargo full-run path/to/rom.nes
```

On Linux, the window, GPU and audio stack need a few system libraries:

```bash
# Ubuntu / Debian
sudo apt-get install -y libxkbcommon-dev libwayland-dev libxkbcommon-x11-dev libasound2-dev libudev-dev
# Arch / CachyOS
sudo pacman -S --needed libxkbcommon wayland alsa-lib systemd-libs
```

macOS and Windows need nothing extra; the optional `retroachievements` feature
needs a C compiler on every platform.

`rustynes --help` lists the command-line options, and `rustynes help` opens an
interactive guide to the controls, hotkeys, mappers, configuration, scripting and
netplay.

### In the browser

The hosted build is at **[doublegate.github.io/RustyNES](https://doublegate.github.io/RustyNES/)**.
To build it yourself, install [trunk](https://trunkrs.dev) and run `trunk serve`
in `crates/rustynes-frontend/web`. Since v3.8.0 the page asks for the current
version on every visit. It uses its stored copy when you are offline, when the
server answers with an error, or when the answer takes more than three seconds;
a new version that arrives late is then ready for the next visit, so an online
visit can still open the older one.

### Settings and where they live

The desktop build keeps its settings in one `config.toml` (on Linux
`~/.config/rustynes/config.toml`; `rustynes help config` lists the path on
every platform). A save that changes it first copies the previous file to
`config.toml.bak`, shifting older copies to `.bak.1` and `.bak.2`, so the three
previous saved versions are kept. On Unix every save that changes it narrows
each backup to your user only (a new copy is `0600`; group and other access are
removed from an older one, and nothing is ever widened), because the file can
hold a RetroAchievements token. A backup that cannot be narrowed keeps its mode
and the save warns, naming it. One its owner cannot read, such as `0044`, can be
restricted by hand with `chmod go-rwx` (which, like the emulator, only removes
access; `chmod` follows a symlink, so check that the `.bak` files are regular
files first). On a file system without Unix modes (FAT, exFAT, CIFS) `chmod`
cannot help: access there is set by the mount options (`umask`, `fmask`), or
move the config directory with `RUSTYNES_CONFIG_DIR`. On Windows the backups
inherit the directory's access, as `config.toml` does. Two
environment variables move everything, for a portable install or a second
profile:

```bash
RUSTYNES_CONFIG_DIR=/path/to/profile/config \
RUSTYNES_DATA_DIR=/path/to/profile/data rustynes path/to/rom.nes
```

`RUSTYNES_CONFIG_DIR` replaces the config directory and `RUSTYNES_DATA_DIR`
the data directory (save states, battery saves, cheats, per-game settings), on
every platform. CI runs every test step under a fresh home with both set, and
the frontend's unit tests cannot obtain the real config path at all
([file locations](docs/user-guide/file-locations.md)).

---

## Features

### Emulation core

- **One master clock.** A single cycle counter drives the CPU, PPU and APU at the
  region-exact ratios (3:1 NTSC and Dendy, 3.2:1 PAL). Every CPU cycle is clocked in
  two halves with the PPU caught up to each, so events inside an instruction are
  visible to the next access.
- **6502.** All 256 opcodes including the unstable ones, per-cycle bus access,
  exact interrupt polling, and OAM and DMC DMA through one unified model.
- **2C02.** A per-dot pipeline, the cycle-resolution sprite-evaluation state
  machine with its hardware overflow bug, and the rendering-time `$2007` behaviour.
  The first frame after power-on is an even one, so the short frames fall where
  the console's do, and Reset reaches the PPU on a front-loading NES and not on a
  Famicom (v3.8.0).
- **2A03.** The non-linear mixer, band-limited synthesis, the analog filter chain,
  and expansion audio for VRC6, VRC7, MMC5, Namco 163, Sunsoft 5B and the FDS, at
  NESdev's documented levels. Two options model late chip revisions: the 2A03's
  repeated sample fetch and the MMC5A.
- **Determinism.** The same seed, ROM and input give a bit-identical framebuffer
  and audio, which is what makes save states, replays, regression tests and
  rollback netplay correct by construction.

### Cartridges

- **265 mapper families**, written from the NESdev wiki (and, for two boards,
  documented behavioural prose; for the Rainbow board, mapper 682, its
  maker's published mapper document, covering its expansion audio and
  extended video modes, with the Wi-Fi link stubbed; see
  [`docs/originality-and-provenance.md`](docs/originality-and-provenance.md))
  and pinned by test ROMs, unit tests and a commercial-ROM oracle. [`docs/mappers.md`](docs/mappers.md)
  lists every family, its tier and its evidence.
- **Four-screen boards** (mappers 4, 99, 151, 206 and others with the header's
  mark) get the cartridge's other two nametables (v3.8.0; before, two of the four
  screens mirrored the others).
- **Self-flashing homebrew boards** (GTROM, UNROM 512) emulate their SST39SF040
  flash chip, so games that save by rewriting their own ROM keep those saves.
- **Battery saves** persist on desktop, Android and iOS, and in the browser
  (`IndexedDB`), where netplay and movies no longer overwrite them (v3.8.0).
- **Famicom Disk System** with a user-supplied `disksys.rom`, and **UNIF** boards
  mapped to their iNES numbers.
- **Header corrections on every platform:** a built-in game database fixes known
  bad mapper, mirroring and region headers on desktop, web, Android, iOS and the
  libretro core alike. A correct NES 2.0 header is never overridden. Saves are
  keyed by the ROM's contents, not its header, so a corrected header keeps them.
- **An optional Famicom console model**, whose PPU leaves reset before the CPU,
  for the few carts that depend on it.
- **The EPSM** (v3.7.5), the Expansion Port Sound Module: a Yamaha YMF288 on
  the expansion port, with six FM channels, three SSG channels and six drums,
  in pure Rust from Yamaha's documents, the nesdev wiki and black-box
  measurements ([sources](docs/originality-and-provenance.md#the-epsms-ymf288-v375-its-sources-as-the-author-states-them)). The drums play
  from the user's own copy of Yamaha's rhythm ROM, which RustyNES does not
  include; see [`docs/epsm.md`](docs/epsm.md).

### Playing

- **Netplay:** GGPO-style rollback for two to four players over UDP or browser
  WebRTC, with a deployable signaling bundle in [`deploy/`](deploy/).
  Spectators can join a match mid-session through the hosted relay, which
  carries only the players' confirmed inputs. An opt-in desync report names
  the frame, part of the console and byte where two peers first differed
  ([`docs/netplay-session.md`](docs/netplay-session.md)).
- **RetroAchievements** on desktop, Android, iOS and the libretro core.
- **Ghost racing** (desktop, v3.8.0): your best run, or a `.rnm` recorded with
  v3.7.4 or later, plays beside you on a second console, with its player drawn
  translucently. It works offline, and keeps the fastest runs for each game, start
  and goal; same-seed challenges are files you give a friend, and daily challenges
  and shared races use our online service only if you turn it on. A listed time is
  a claim until **Check** has replayed it on your own copy of the game
  ([`docs/ghost-racing.md`](docs/ghost-racing.md)).
- **Speed and pacing:** 25-300% speed, fast-forward, frame advance, rewind,
  run-ahead, and display-synced, VRR or wall-clock pacing. Since v3.8.0 the window
  answers during fast-forward, and on a computer too slow for full speed, instead
  of waiting up to seconds between frames.
- **Input:** USB gamepads with hot-plug and remapping, turbo, the Four Score,
  Zapper, Arkanoid paddle, Power Pad, keyboards and mouse, and since v3.7.4
  the Hori Track, the Famicom Network Controller and the Famicom Data Recorder
  (tape to and from WAV).
- **Cheats:** a Game Genie encoder with a ~10,800-code database, and raw RAM
  cheats.

### Creating and debugging *(opt-in features)*

- **TAStudio:** a piano-roll editor with a save-state greenzone, lag log,
  markers and a branch tree with diff and merge, and movie import from FCEUX, BizHawk and others.
  Movies record every input the core takes, expansion devices, the microphone,
  Vs. coins, disk swaps and barcode scans included.
- **Speedrun timing:** splits from RAM conditions, timed in master-clock cycles,
  with a fixed-layout memory interface for splitters
  ([`docs/memory-export-interface.md`](docs/memory-export-interface.md)), and
  `rustynes dump-check` to tell whether a ROM file is the dump it claims to be.
- **Homebrew testing:** `rustynes hazards` finds where a program depends on how
  the console powered on, and a read at fault where it can ([`docs/hazards.md`](docs/hazards.md)), and
  `rustynes test-rom`, with a GitHub Action, checks a ROM with Lua assertions
  and picture and audio goldens ([`docs/homebrew-ci.md`](docs/homebrew-ci.md)).
- **Audio stems and NSF ripping:** `rustynes stems` writes each channel and the
  expansion chip as its own WAV, sample-aligned with the mix they sum to, and
  `rustynes nsf-rip` finds a game's music driver and writes a verified NSF
  ([`docs/audio-stems.md`](docs/audio-stems.md)).
- **An MCP server**, `rustynes-mcp`, serving the headless core to a Model
  Context Protocol client, with reproducible fork-and-diff experiments
  ([`docs/mcp-server.md`](docs/mcp-server.md)).
- **A source-level debugger for homebrew**, `rustynes-dap`: debug cc65 and
  llvm-mos C programs from an editor over the Debug Adapter Protocol
  (breakpoints, line stepping, call stack, locals), or through a read-only
  loopback GDB stub ([`docs/dap-debugger.md`](docs/dap-debugger.md)). A Lua
  script launched beside the program is debugged as a second thread, with
  line breakpoints, stepping, its stack, locals and upvalues (v3.7.4).
- **Debugger:** breakpoints on expressions and conditions, R/W/X watchpoints, a
  trace logger, an event viewer, a hex editor, RAM search, a callstack, and
  `ca65` / `cc65` source maps. The APU panel shows the DMC's internals and the
  controller ports' strobe and shift registers, and an opt-in guest 6502
  profiler (the `guest-profiler` feature, part of `full`) gives inclusive and
  exclusive cycles per subroutine and interrupt handler, in the panel and over
  MCP and DAP. The inspectors become editors on request,
  including PRG-ROM and CHR-ROM while the game runs.
- **ROM hacking:** live ROM edits are recorded as a BPS patch, with RAM pins
  in a sidecar file, and `rustynes patch-regress` replays a movie on the
  clean and the patched ROM to find the first frame that differs
  ([`docs/live-patch-recorder.md`](docs/live-patch-recorder.md)).
- **Lua 5.4 scripting:** memory and state access, per-frame and per-access
  callbacks, an HUD, and host IPC for automation (HTTP, WebSockets and OS
  shared memory). See
  [`docs/scripting.md`](docs/scripting.md).
- **HD packs:** a Mesen-format loader with OGG audio, and a builder that authors
  packs from the running game.
- **A/V recording** to `.mp4` / `.mkv` through `ffmpeg`.

### Display and audio

- An NES-NTSC composite / S-video filter, a CRT and scanline shader stack, hqNx
  and xBRZ upscalers, and a constrained RetroArch `.slangp` importer.
- Custom `.pal` palettes, a generated NTSC palette, palette presets decoded under
  published TV decoder matrices (Sony CXA1870S), and a choice of analog filter
  models.
- An optional model of the console's board-level composite output stage
  (amplifier and RC network) in the raw-signal decode pass.
- An NSF / NSFe player through the real APU and expansion synths.
- A 5- or 20-band graphic equalizer on the output (a flat setting leaves the
  audio bit-identical).
- Every display option is off the core's path, so the emulated framebuffer is
  unchanged by it.

### Mobile

- **Android:** a Jetpack Compose app with touch and hardware controllers,
  the shared shader stack, save states, netplay, RetroAchievements and Lua.
  A sideload build: no APK is attached to the GitHub Releases, so build one
  from `android/` as [`docs/android.md`](docs/android.md) describes.
- **iOS / iPadOS:** a SwiftUI app on Metal with GameController support, iCloud
  save sync and ReplayKit, box art, a home-screen widget that reopens the last
  game, and play on an external display. Its channel is TestFlight, but no
  build is published until the maintainer provisions the signing secrets; it
  builds from source. See
  [`docs/ios.md`](docs/ios.md).
- **On both:** the desktop's 20-band equalizer and its Game Genie code
  database, and a switch for the per-game picture corrections.

Both apps run the same core as desktop, and both are free: RustyNES is
permanently non-commercial ([ADR 0035](docs/adr/0035-rustynes-is-permanently-non-commercial.md)).

---

## Controls

Every binding can be changed in Settings or in the TOML config; the
[controls guide](docs/user-guide/controls.md) has the full list. USB gamepads bind
to player 1 automatically.

| Action | Player 1 | Player 2 |
| --- | --- | --- |
| D-pad | Arrow keys | W / A / S / D |
| A / B | Z / X | Q / E |
| Start / Select | Enter / Right Shift | P / R |

| Action | Key | Action | Key |
| --- | --- | --- | --- |
| Pause | Space | Save / load state | F1 / F4 |
| Fast-forward (hold) | Tab | Rewind (hold) | F5 |
| Frame advance | `\` | Reset / power cycle | F2 / F3 |
| Speed up / down / reset | = / - / 0 | Open ROM | F12 |
| TAS record / play / branch | F6 / F7 / F8 | FDS disk side | F9 |
| Menu bar | M | Vs. coin | F10 |
| Debugger | `` ` `` | Fullscreen | F11 |
| Quit | Esc | Famicom microphone | N (hold) |

---

## Accuracy

| Suite | Result |
| --- | --- |
| **AccuracyCoin** | **147/147 (100.00%)** at upstream `a4807f1`, read from RAM rather than the screen |
| `nestest` | 0-diff against the Nintendulator log |
| blargg `cpu_interrupts_v2` | 5/5, and the unstable-store tests 6/6 |
| blargg APU (NTSC and PAL) | 11/11 and 10/10 |
| blargg `apu_test` frame-counter probes | 10/10 |
| blargg MMC3 (`mmc3_test_2`) | 5/6 strict, `4-scanline_timing` included (all 13 sub-tests); `6-MMC3_alt` tests the NEC revision, which the Sharp default is not, by design |
| `region_timing` | 4/4, including PAL's 3.2:1 ratio |
| Holy Mapperel | every committed variant reports detail code `0000` |
| Tengen RAMBO-1 (Chris Teague's hardware suite) | 65/65, since v3.7.4 |
| Commercial-ROM oracle | SHA-256-pinned dumps you supply, checked for byte-identical frames and audio |

[`docs/STATUS.md`](docs/STATUS.md) is the single source of truth for the
per-suite counts; every remaining known approximation is listed, with its
evidence, in [`docs/accuracy-ledger.md`](docs/accuracy-ledger.md). When a
document and a passing test ROM disagree, the ROM wins: that is this project's
definition of cycle-accurate.

**Mapper tiers.** Of the 265 families, 181 are *accuracy-gated*: 51 Core and 130
Curated, each backed by a test ROM, a commercial dump, or a precise register
description with a synthetic fixture. The other 84 are *BestEffort*: their
documentation is thin, and a CI gate keeps them out of every accuracy claim.
[`docs/mappers.md`](docs/mappers.md) gives each family's tier and evidence.

---

## Platforms

| Platform | Status |
| --- | --- |
| Linux `x86_64`, Windows `x86_64`, macOS (Apple silicon) | Release binaries |
| macOS (Intel), Linux ARM64 | Build from source |
| WebAssembly | [Hosted](https://doublegate.github.io/RustyNES/) and buildable |
| Android (arm64) | Build from source (sideload APK) |
| iOS / iPadOS | Build from source (TestFlight once signing is provisioned) |
| RetroArch | `rustynes_libretro` core, published by the libretro buildbot |

A GPU with a `wgpu` backend is required: Vulkan, Metal, DX12, or WebGPU / WebGL2 in
the browser. The headless core runs a frame in about 4 ms on an Intel i9-10850K,
about four times faster than real time; [`docs/performance.md`](docs/performance.md)
has the measurements.

---

## Architecture

RustyNES is a Cargo workspace of focused crates. Three decisions carry the design,
detailed in [`docs/architecture.md`](docs/architecture.md) and
[`docs/scheduler.md`](docs/scheduler.md):

1. **One master clock.** Each CPU cycle runs in two halves around its bus access,
   and the PPU is caught up to each half; the APU, the mappers' counters and DMA
   advance with the cycle.
2. **The bus owns everything mutable.** It holds the PPU, APU, cartridge, work RAM
   and controllers, and the CPU borrows it one instruction at a time. That single
   choice avoids the borrow-checker fight of the alternative.
3. **A one-directional dependency graph.** The chip crates are `no_std` and do not
   depend on each other (the mapper crate only uses the APU's sound chips), so
   each can be fuzzed and benchmarked alone.

<p align="center">
  <img src="images/RustyNES_Arch-Blueprint_2-v2.png" alt="RustyNES v3.8.0 architecture blueprint: one master clock (21.477272 MHz NTSC; CPU /12, PPU /4), the system bus that owns the PPU, APU, mapper, work RAM and controllers, the crate graph (hosts and tools depend on rustynes-core, which depends on the cpu, ppu, apu and mappers crates), the CPU and PPU memory maps, the v3.8.0 feature set and the release milestones from v1.0.0 to v3.8.0" width="800">
</p>

| Crate | Role |
| --- | --- |
| `rustynes-cpu`, `rustynes-ppu`, `rustynes-apu` | The 6502, 2C02 and 2A03 |
| `rustynes-mappers` | 265 mapper families, expansion audio, the UNIF loader |
| `rustynes-core` | The bus, scheduler, console and save states |
| `rustynes-frontend` | The `winit` + `wgpu` + `cpal` + `egui` application (`rustynes`) |
| `rustynes-netplay` | Rollback netcode over UDP and WebRTC |
| `rustynes-script` | Sandboxed Lua 5.4 |
| `rustynes-cheevos`, `rustynes-ra` | RetroAchievements |
| `rustynes-hdpack`, `rustynes-gfx-shaders` | HD packs and the shared WGSL shaders |
| `rustynes-mobile`, `rustynes-android`, `rustynes-ios` | The mobile bridge and platform glue |
| `rustynes-libretro` | The RetroArch core |
| `rustynes-gamedb` | The per-game header-correction database |
| `rustynes-mcp` | A Model Context Protocol server over the headless core (`rustynes-mcp`) |
| `rustynes-dap` | A Debug Adapter Protocol server and GDB stub for cc65 / llvm-mos homebrew (`rustynes-dap`) |
| `rustynes-probe` | Deterministic re-simulation: replay under a variation and find the first divergence |
| `rustynes-test-harness` | Integration tests and the accuracy oracles |
| `rustynes-cosim` | The co-simulation oracle for the MiSTer core (outside the workspace) |

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 30, "rankSpacing": 48, "padding": 12, "wrappingWidth": 360, "curve": "basis"}}}%%
flowchart TB
  CORE["One Deterministic Core<br/>(rustynes-core: CPU, PPU, APU, mappers)"]
  CORE --> D["Desktop App<br/>Windows,<br/>macOS, Linux"]
  CORE --> W["Browser<br/>(WebAssembly)"]
  CORE --> M["Android and<br/>iOS Apps"]
  CORE --> L["RetroArch Core<br/>(libretro)"]
  CORE --> T["Tools: MCP server,<br/>DAP debugger,<br/>hazard finder, test-rom"]
  CORE -. "golden traces" .-> F["MiSTer FPGA Core<br/>(Checked Cycle<br/>by Cycle)"]
  D ~~~ L
  W ~~~ T
  M ~~~ F
  %% style: subject classes (docs/images/STYLE.md)
  classDef cpu fill:#E98592,stroke:#D7263D,stroke-width:1.5px,color:#471922
  classDef ppu fill:#89A5DE,stroke:#2D5FC4,stroke-width:1.5px,color:#1A2845
  classDef apu fill:#7DBC9A,stroke:#17874A,stroke-width:1.5px,color:#153226
  classDef cartridge fill:#F6C960,stroke:#55545E,stroke-width:1.5px,color:#24242B
  classDef bus fill:#BAB1E2,stroke:#5C547E,stroke-width:1.5px,color:#37344A
  classDef frontend fill:#A092D3,stroke:#4F3C93,stroke-width:1.5px,color:#231E39
  classDef service fill:#EFD495,stroke:#55545E,stroke-width:1.5px,color:#24242B
  classDef mister fill:#A3334A,stroke:#58131D,stroke-width:1.5px,color:#FFFFFF
  classDef refused fill:#FDEAE2,stroke:#8C3E1A,stroke-width:1.5px,color:#24242B,stroke-dasharray:6 3
  classDef neutral fill:#EFEFF1,stroke:#58575E,stroke-width:1.5px,color:#24242B
  classDef release fill:#F9BD82,stroke:#55545E,stroke-width:1.5px,color:#24242B
  class CORE bus
  class D,W,M,L frontend
  class F mister
```

---

## Documentation

| | |
| --- | --- |
| [User guide](docs/user-guide/README.md) | Installing, controls, save states, the debugger, configuration, FAQ |
| [Documentation handbook](https://doublegate.github.io/RustyNES/docs/) | The subsystem specs and user guide as a website |
| [API documentation](https://doublegate.github.io/RustyNES/api/) | Rustdoc for the whole workspace |
| [Status](docs/STATUS.md) | Current state: per-suite results, the mapper matrix, feature flags |
| [Changelog](CHANGELOG.md) | Every release, newest first |
| [Hardware specs](docs/) | [CPU](docs/cpu-6502.md), [PPU](docs/ppu-2c02.md), [APU](docs/apu-2a03.md), [mappers](docs/mappers.md), [testing](docs/testing-strategy.md), [netplay](docs/netplay-webrtc.md) |
| [Decisions](docs/adr/) | Architecture Decision Records |
| [Libretro core](docs/libretro/WALKTHROUGH.md) | The RetroArch core and how to set it up |
| [Accuracy ledger](docs/accuracy-ledger.md) | Every known approximation, with its evidence |
| [Privacy policy](PRIVACY.md) | What the optional online services (netplay lobby, TURN relay, online challenges, browser RetroAchievements proxy) receive and keep; also [on the web](https://doublegate.github.io/RustyNES/privacy/) |

---

## Current release

RustyNES's current release is **v3.8.0 "Slipstream"** (2026-12-20). What it
changed is in [`CHANGELOG.md`](CHANGELOG.md), which lists every release back to
v0.1.0, and in the [release notes](.github/release-notes/); the binaries are on
the [Releases page](https://github.com/doublegate/RustyNES/releases).

v3.8.0 is a feature release: you can race a recorded run as a ghost, with
same-seed and daily challenges; 43 more mapper families load (265); the VRC7's
FM sound, four-screen cartridges, music files with expansion sound and the web
version's saves are right. It raises the emulation epoch from 13 to 14, so it
refuses a v3.7.6 movie or netplay peer. The whole is now under the GNU GPL,
version 3 only ([ADR 0054](docs/adr/0054-the-geranes-ports-and-gpl-version-3-only.md)).

**Compatibility.** `.rnm` movies and netplay sessions carry the emulation
epoch they were made under
([ADR 0045](docs/adr/0045-a-core-timing-epoch-guards-movies-and-netplay.md)). A
release that changes what the emulator produces raises it, and a movie or peer
from a different epoch is refused with its reason rather than replayed wrong.
Save states are not tied to the epoch; they carry their own format version,
and a state a release can no longer read is refused, which its CHANGELOG entry
says.

---

## Roadmap

The plan is [`to-dos/ROADMAP.md`](to-dos/ROADMAP.md), with one plan file per
release in [`to-dos/plans/`](to-dos/plans/README.md) (shipped plans in
[`to-dos/archive/plans/`](to-dos/archive/plans/README.md)), indexed by the
[v3.1-to-v4.0 line plan](to-dos/plans/v3.1-to-v4.0-line-plan.md). In outline:

- **v3.8.1** (next): the remediation release on v3.8.0: the MiSTer core's Disk
  System same-cycle races and the other RTL defects review found, new bitstreams,
  and the oracle's figure, document, tooling and CI leftovers
  ([`v3.8.1-plan.md`](to-dos/plans/v3.8.1-plan.md)).
- **v3.9.0:** the MiSTer RTL feature freeze and its release-candidate pair.
- **The hardware release** (the last v3.9.x): the MiSTer core on a SuperStation
  One and the mobile apps on real devices, with the fixes each produces
  ([`v3.x-hardware-verification-plan.md`](to-dos/plans/v3.x-hardware-verification-plan.md)).
- **v4.0.0:** the remaining public enums made `#[non_exhaustive]`, and MiSTer
  feature parity.

A free mobile store listing may follow, with no monetization of any kind.

---

## The MiSTer core

A sibling project writes a **new** NES core in SystemVerilog for the MiSTer FPGA
platform, from public hardware documentation, and uses this emulator as its
verification oracle through `crates/rustynes-cosim`. RustyNES itself is not being
ported to an FPGA: what can be built is a new implementation checked against this
one, cycle by cycle.

Its co-simulation ladder covers the 6502, the bus and interrupts, the 2C02, the
2A03, AccuracyCoin parity, the mappers it implements, save states and the
Famicom Disk System. Each release attaches a timing-closed bitstream pair, an
off-die build and an on-die "Lite" build, as a **release candidate, not
hardware-verified**; the release notes give each pair's ladder result and
timing margins. **No hardware has run any bitstream yet**, so a booting core, a
synced display, audible sound and a working pad are not claimed. The details,
and what each rung can and cannot verify, are in [`docs/mister.md`](docs/mister.md).

<p align="center">
  <img src="screenshots/mister-montage.png" alt="Six commercial titles rendered by the MiSTer core's RTL under Verilator, each byte-identical to this emulator" width="800">
  <br>
  <sub>Six commercial cartridges, one per supported board, rendered by the MiSTer core's RTL under
  Verilator, each <b>byte-identical to this emulator</b> over all 61,440 pixels. <b>No hardware has run it.</b></sub>
</p>

---

## Contributing

Contributions of every kind are welcome. [`CONTRIBUTING.md`](CONTRIBUTING.md)
explains the quality gates, the Conventional Commit format, and the rule that a
change to chip behaviour updates its `docs/<subsystem>.md` in the same pull request.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Questions are welcome in
[GitHub Discussions](https://github.com/doublegate/RustyNES/discussions).

---

## License

RustyNES is distributed under the **[GNU GPL, version 3](LICENSE)**
(`GPL-3.0-only`).

It is a **derivative work** of GPL-licensed NES emulators: it incorporates code
derived from **Mesen2** (GPL-3.0-or-later), for 47 files from **GeraNES**
(GPL-3.0-only), 22 of them on uncertainty, and, for a few subsystems, from
**puNES**, **FCEUX** and **Nestopia UE** (GPL-2.0-or-later). As we read the
licences, two things hold the whole at version 3, without the "or later" it had from
v2.2.9 to v3.7.6: the files credited to GeraNES, and the Game Genie tables from
**libretro-database**, whose licence, CC BY-SA 4.0, is compatible with GPL version 3 only ([ADR 0054](docs/adr/0054-the-geranes-ports-and-gpl-version-3-only.md),
[ADR 0055](docs/adr/0055-what-our-text-names-is-credited.md)).
Every other file keeps its own terms: most of the project's own are
GPL-3.0-or-later, some add another licence or have a different one. To reuse a
single file, read its header or its entry in [`REUSE.toml`](REUSE.toml).

An earlier version described the derived code as "oracle cross-checks" and
licensed the project MIT/Apache-2.0, which was wrong; after a NESdev community review the project was relicensed and
every derivation credited in
[`docs/originality-and-provenance.md`](docs/originality-and-provenance.md) and
[`NOTICE`](NOTICE) ([ADR 0036](docs/adr/0036-relicense-gplv3-derivative-work.md)).

How that happened, and the rules that keep it from recurring, are public:
[`docs/provenance-failure-postmortem.md`](docs/provenance-failure-postmortem.md)
and [`docs/ai-emulator-provenance-guardrails.md`](docs/ai-emulator-provenance-guardrails.md).
Reference emulators are black-box oracles: their output may be compared, and their
source is never read.

Permissive components (emu2413, TriCNES, `rcheevos`, blip_buf,
`rust-libretro-sys`, `libretro.h`, Lua, ares and the bundled fonts) are credited
in `NOTICE`. The test ROMs under `tests/roms/` are CC0, MIT,
zlib or similarly permissive where their authors licensed them; blargg's and
kevtris's suites and the ROMs mirrored from `christopherpow/nes-test-roms` state no
licence and are redistributed as test material that the GPL does not cover
([`tests/roms/LICENSES.md`](tests/roms/LICENSES.md)). **No commercial ROMs are
included**: dumps for the commercial-ROM oracle must come from cartridges you own.
Screenshots of commercial games, including two images in this README, show
their publishers' artwork, which the GPL does not cover and no licence here
grants.

The tree follows the [REUSE 3.3](https://reuse.software/spec-3.3/) specification:
every file's copyright and licence are stated in its own SPDX header or in
[`REUSE.toml`](REUSE.toml), with every licence text under [`LICENSES/`](LICENSES/).
Run `uvx reuse lint` (or `pipx run reuse lint`) to check; CI runs it on every
pull request.

---

## Acknowledgments

- The **[NESdev wiki](https://www.nesdev.org/wiki/)** community, for decades of
  hardware documentation and research.
- **[Mesen2](https://github.com/SourMesen/Mesen2)**, the primary derivation source,
  and **[higan](https://github.com/higan-emu/higan)** and
  **[ares](https://github.com/ares-emulator/ares)**, which set the accuracy bar.
- **[puNES](https://github.com/punesemu/puNES)**,
  **[FCEUX](https://github.com/TASEmulators/fceux)** and
  **[Nestopia UE](https://github.com/0ldsk00l/nestopia)**, for specific subsystems.
- **[TetaNES](https://github.com/lukexor/tetanes)**, for the bus-owns-everything
  lesson.
- **blargg**, kevtris' **nestest**, Tepples' **[Holy Mapperel](https://github.com/pinobatch/holy-mapperel-build)**
  and 100thCoin's **[AccuracyCoin](https://github.com/100thCoin/AccuracyCoin)**, which
  define "cycle-accurate" here.
- **[RetroAchievements](https://retroachievements.org/)** and
  **[`rcheevos`](https://github.com/RetroAchievements/rcheevos)**.
- **[emu2413](https://github.com/digital-sound-antiques/emu2413)** (VRC7 audio) and
  **[TriCNES](https://github.com/100thCoin/TriCNES)** (PPU and DMA models).
- The shader authors whose looks RustyNES reimplements: CRT-Royale, crt-guest-advanced,
  Sony Megatron, [NTSC-CRT](https://github.com/LMP88959/NTSC-CRT) and Bisqwit's
  composite model.
- **lordra9-svg**, who contributed nine mapper families in v3.7.2 (59, 108, 196,
  199, 216, 222, 224, 319 and 558).

Full attribution is in [`NOTICE`](NOTICE).

### Citation

```bibtex
@software{rustynes2026,
  author  = {RustyNES Contributors},
  title   = {RustyNES: A Cycle-Accurate NES Emulator in Rust},
  year    = {2026},
  url     = {https://github.com/doublegate/RustyNES},
  note    = {Cycle-accurate NES emulator; AccuracyCoin 147/147, nestest 0-diff}
}
```

<p align="center">
  <a href="#quick-start">Get started</a> ·
  <a href="https://doublegate.github.io/RustyNES/">Play in the browser</a> ·
  <a href="CONTRIBUTING.md">Contribute</a> ·
  <a href="https://github.com/doublegate/RustyNES/discussions">Discuss</a>
</p>
