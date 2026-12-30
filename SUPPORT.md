# Support

Thank you for using RustyNES! This document provides guidance on how to get help and support.

## Getting Help

### Before Asking for Help

1. **Check the Documentation**
   - [README.md](README.md) - Project overview and quick start
   - [docs/](docs/) - Comprehensive documentation
   - [`to-dos/ROADMAP.md`](to-dos/ROADMAP.md) - Current development status (the root `ROADMAP.md` is the project-level roadmap, updated with each release)
   - [FAQ](#frequently-asked-questions) - Common questions (below)

2. **Search Existing Resources**
   - [GitHub Issues](https://github.com/doublegate/RustyNES/issues) - Known bugs and feature requests
   - [GitHub Discussions](https://github.com/doublegate/RustyNES/discussions) - Community Q&A
   - [Closed Issues](https://github.com/doublegate/RustyNES/issues?q=is%3Aissue+is%3Aclosed) - Previously resolved issues

3. **Verify You Have the Latest Version**

   ```bash
   git pull origin main
   cargo build --release --workspace
   ```

---

## Support Channels

### GitHub Discussions (Recommended)

For questions, ideas, and general discussion:

[Start a Discussion](https://github.com/doublegate/RustyNES/discussions)

**Use discussions for:**

- General questions about RustyNES
- Usage help ("How do I...?")
- Feature ideas and brainstorming
- Showing off your projects using RustyNES
- Community chat

**Categories:**

- **Q&A**: Ask questions and get answers
- **Ideas**: Share feature ideas and enhancements
- **Show and Tell**: Share your projects and screenshots
- **General**: Everything else

### GitHub Issues

For bug reports and concrete feature requests:

[Create an Issue](https://github.com/doublegate/RustyNES/issues/new/choose)

**Use issues for:**

- Bug reports (crashes, incorrect behavior)
- Specific feature requests
- Documentation errors
- Build problems

**Do NOT use issues for:**

- General questions (use Discussions)
- Support requests (use Discussions)
- Vague ideas (use Discussions first)

### Community Resources

**NESdev Community** (for general NES emulation questions):

- [NESdev Wiki](https://www.nesdev.org/wiki/)
- [NESdev Forums](https://forums.nesdev.org/)
- [NESdev Discord](https://discord.gg/nesdev)

**Rust Community** (for Rust language questions):

- [Rust Users Forum](https://users.rust-lang.org/)
- [Rust Discord](https://discord.gg/rust-lang)
- [r/rust on Reddit](https://www.reddit.com/r/rust/)

---

## Frequently Asked Questions

### General Questions

**Q: What is RustyNES?**

A: RustyNES is a cycle-accurate NES emulator written in pure Rust, clearing the Mesen2 / higan / ares accuracy bar, with advanced features like netplay, TAS tools, and RetroAchievements.

**Q: Can I use RustyNES now?**

A: Yes. RustyNES is well past its first stable release — the current release is **v3.8.3 "Straightedge"** — accuracy tests that can fail, and the four programs they had hidden, fixed; progress that is no longer lost on the desktop, in the browser, on phones and in RetroArch; boards that follow their pages; `EMULATION_EPOCH` rises from 15 to 16, so movies, shared races and netplay partners of v3.8.2 and earlier are refused with a reason (a player who joins a host on v3.8.1 or earlier sees a time-out); the MiSTer core's v3.8.3 is a new release-candidate pair with three more boards and NSFe music (fitter seed 1 off the die, 8 on it), verified in simulation only (ADR 0043), with KI-1 kept as a known limit. Built on **v3.8.2 "Fairlead"** — ghost races keep their speed and draw a ghost only when something says who the player is, save states, rewind and cheats work without a RetroAchievements login, a save comes back after a movie, and breakpoints and HD packs work in the default build; `EMULATION_EPOCH` rises from 14 to 15, so movies and netplay partners of v3.8.0 and v3.8.1 are refused with a reason (a player who joins one of those hosts sees a time-out); the MiSTer core's v3.8.2 is a new release-candidate pair in which a reset or a load no longer spoils a save, fitter seed 8 off the die and 10 on it, verified in simulation only (ADR 0043), with KI-1 kept as a known limit. Built on **v3.8.1 "Whetstone"** — a remediation release: the web demo draws in Chrome, the core runs slightly faster with the same output, the handbook is built with Zensical and its figures zoom, every figure follows the page's light or dark theme, and the MiSTer core's known defects of v3.8.0 are fixed in two rebuilt bitstreams; `EMULATION_EPOCH` stays 14. Built on **v3.8.0 "Slipstream"** — a feature release: race a recorded run as a ghost, same-seed and daily challenges, 43 more mapper families (265), the VRC7's FM sound, four-screen cartridges, the web version keeps your save, and emulation epoch 14. Built on **v3.7.6 "Readback"** — a bug-fix release: in-game saves of Famicom Disk System games, which failed with `ERR 24` in every older release tried (v1.2.0 to v3.7.5), now work, with the drive writing block gaps and its CRC as the hardware does; the default NES sound no longer cuts bass below 440 Hz; and eight carried tickets across scripting, debugging and HD packs are settled (`EMULATION_EPOCH` 12 to 13; the MiSTer core stays at v3.7.5). Built on **v3.7.5 "Sideband"** — the EPSM, the Expansion Port Sound Module: a Yamaha YMF288 in pure Rust, written from documentation and black-box measurements, with six FM channels, three SSG channels and six drums played from the user's own rhythm ROM; a debugger view with a mute per voice; a Linux binary aligned for speed; and emulation epoch 12 (the MiSTer core has no EPSM). Built on **v3.7.4 "Mosaic"** — the 2026-12 emulation-digest synthesis in five waves: the Tengen RAMBO-1 passing a hardware test suite 65 of 65, the MMC5's audio on its own frame clock, a 21 ms PPU open-bus decay by default, five mapper families (222 in all) among them Broke Studio's Rainbow, three Famicom input devices, Lua scripts debugged beside the program and emulation epoch 11, and on the MiSTer core the wave 3 changes ported to the RTL with new seed-11 bitstreams. Built on **v3.7.3 "Hallmark"** — AccuracyCoin re-synced to upstream `a4807f1` and still passed 147 of 147 with no emulator change, every config backup narrowed to owner-only access on Unix by each save that changes the settings (one that cannot be narrowed keeps its mode, with a warning), and the MiSTer core's unverified end-of-head FDS finding refuted by a new claim. Built on **v3.7.2 "Welcome"** — nine mapper families contributed by lordra9-svg (217 in all), a desktop binary that opens with no ROM and keeps three backups of its settings file (created owner-only on Unix), Rust 1.100.1 with egui 0.38, and three of the MiSTer core's four known FDS and save edges fixed (the save transfer across a cartridge load waits for hardware). Built on **v3.7.1 "Imprint"** — every file labelled with its copyright holder and licence (REUSE 3.3), the test ROMs whose authors stated no licence no longer called public domain, the licence notices shipped in the Android and iOS apps and on the web site, the MiSTer core's FDS drive and battery saves fixed, and a fresh spectator id for each hosted match. Built on **v3.7.0 "Spindle"** — the Famicom Disk System on the MiSTer core, spectators who join a match through the hosted relay, opt-in desync forensics, live ROM edits recorded as BPS patches, and the mobile extras. Built on **v3.6.2 "Latchkey"** — the latest AccuracyCoin, passed in full (147 of 147), and *Rad Racer*'s stray tiles at the right of the road and the horizon hidden by a switchable per-game correction that departs from hardware on purpose, raising the emulation epoch to 10. Built on **v3.6.1 "Threshold"** — every dependency at its newest compatible release in one change, the MMC5's background-fetch window ended where rendering ends in both cores, the MMC5 split's first two tiles taken from the right row, a TAStudio project bounded by its decoded size, and, on the MiSTer core, save states tied to their region and the MMC5 on PAL and Dendy. Built on **v3.6.0 "Octave"** — the noise channel plays at its documented pitch (about an octave higher than before, in every game that uses it; epoch 8), NSF files play again, the MiSTer core runs PAL and Dendy consoles at full speed, and a source-level homebrew debugger, audio stems, NSF ripping and libretro Core Options v2 arrive. Built on **v3.5.1 "Reprise"** — the MMC5's split-screen and extended-attribute CHR banks apply only while the PPU renders, in both cores, a key held while it is rebound is released, and devices and pipes are refused as files to open. Built on **v3.5.0 "Chorus"** — creator tools: movies record every input the core takes (.rnm format 7), Lua gains WebSockets and real shared memory, an MCP server, speedrun auto-timing and dump checks arrive, the MMC5 scanline IRQ is fixed (epoch 6), and the MiSTer core adds the MMC5, VRC6, Namco 163, VRC7 (silent) and Bandai FCG boards, off the die only. Built on **v3.4.2 "Countersign"** — the RetroArch core loads on Apple Silicon Macs again. Built on **v3.4.1 "Beacon"** — the hosted netplay lobby live with the browser and mobile builds pointing at it (the TURN relay deployed but held off: Cloudflare kept honouring expired and revoked credentials), the browser RetroAchievements build fixed (web RA held until RetroAchievements answers the integration request), version-named MiSTer release assets, and the MiSTer save engine's cartridge-change defects and v3.4.0's two build findings fixed. Built on **v3.4.0 "Waypoint"** — netplay authenticated and three and four players on the desktop, RetroAchievements hardcore held to RA's full block list, the hosted services shipped as code (deployed in v3.4.1), the window thread's CPU halved, and the MiSTer core's headline build made the off-die one, with save states, rewind and Phase F3a's boards. Built on **v3.3.0 "Plumbline"** — v3.2.0's leftovers settled and its claims re-measured: CHR-RAM writes go through the bank registers on seven boards, mapper 71 decodes its bank select as documented, v3.1.x Bandai states load again, a v3.2.0 performance figure is withdrawn, the IRQ trace goldens became a test, and, in simulation, the MiSTer core's off-die build reads CHR-RAM back and loads CHR correctly. Built on **v3.2.0 "Confluence"** — every v3.2.0 branch in both repositories brought into one release: 17 mapper families (208 in all), the VRC4 IRQ fix, an AI remediation branch audited change by change, netplay protocol 8, slim libretro states, and sixteen more boards on the MiSTer core. Built on **v3.1.0 "Bellwether"** — the AccuracyCoin re-sync and an honest 146/146, the CPU overclock and the sprite-limit option in movies and netplay, PAL emphasis, the alternate MMC3, rewind and run-ahead on the Vs. cabinet, and the MiSTer core matched to all of it. Built on **v3.0.1 "Mortar"** — a maintenance release: one game's graphics fixed, the MiSTer core's last MMC3 rule exception tested, Rust 1.99 everywhere, every unanswered bot review answered, and the plan to v4.0.0. Built on **v3.0.0 "Cornerstone"** — the API major: every break since v2.x in one place, a core timing epoch for movies and netplay, the last MMC3 timing gap closed in both cores, and a release-candidate MiSTer core. Built on **v2.9.9 "Ballast"** — the release candidate for v3.0.0: the audits re-run, MMC3 and MMC5 by their documentation, audio exact across save states, and the MiSTer core moved onto it. Built on **v2.9.8 "Vanguard"** — the preparation release for v3.0.0: v3.0.0's breaking changes landed early (a save identity that ignores the header, old states and movies refused, movies and netplay that record the machine, the API removals), every staged game was booted and the defects found were fixed, and the game database's corrections reach every platform. Built on **v2.9.7 "Tandem"** — the desktop's features on the web and on phones, the release binaries built with every native feature, and a PPU A12 fix found by real games: Acclaim's MC-ACC games, the J.Y. ASIC and mapper 91 now count at their documented rates. Built on **v2.9.6 "Roster"** — seventeen mapper families written from their NESdev pages (174 → 191), GTROM promoted to Curated with a modelled flash chip whose saves persist, mapper 4's NES 2.0 submappers corrected (MMC6, NEC, MC-ACC, T9552), and the local commercial suites re-baselined after drifting unread since about v2.0.0. Built on **v2.9.5 "Caliper"** — every open accuracy item measured, then fixed or closed: four fixes red first (the `apu_test` frame-counter coincidence, the composite 2C02 scanline-0 sprite glitch, OAM DMA filling the PPU I/O latch, KS7032 at `$6000`), 49 unreferenced test ROMs gated, the MMC3 M2-edge filter lever tried and refuted, and a save-state epoch (`PPU_SNAPSHOT_VERSION` 11). Built on **v2.9.4 "Plumb"** — the records made true, and CI made to run what it only linted: v3.0.0 decided as the API major with a release-candidate core (ADR 0043), CI now running 63 feature-gated tests it never ran, the eight fuzz targets and a 70% line-coverage floor, the mapper tiers, store status and deferred-features catalogue corrected against the code, and the OAM-decay model recorded as derived from Mesen2. Built on **v2.9.3 "Handset"** — the old review threads closed and the mobile run prepared: every dependency moved to its newest release (egui 0.36 with wgpu 30, rcheevos 12.5.0), all 244 review threads left unanswered on PRs #7-#97 answered and the ten findings that still held fixed (Action 53 multicarts rebuilt to the NESdev spec, and a ROM header editor that no longer rewrites bytes you did not edit or saves mappers from 16 up as the wrong mapper), and the Android unit tests and the iOS renderer added to CI. Built on **v2.9.2 "Candidate"** — the full audit acted on, and the release-candidate pair: all 32 findings of a fifth audit have a verdict and 16 are fixed, save states keep the cartridge RAM of twelve board families they used to drop, the MiSTer core no longer loses an NMI raised inside a DMA, and both bitstreams are cut for the SuperStation One session. Built on **v2.9.1 "Hone"** — what the optimisation bars measure, and what clears them: the A/B tool had been timing the old code on both sides of every code comparison and is fixed, a two-screen Vs. cabinet saves about 9x faster, the off-die MiSTer build keeps CHR in its own SDRAM bank, and both bitstreams are pinned at fitter seed 2 and rebuild byte-identically. Built on **v2.9.0 "Survey"** — every audit re-checked, and the SuperStation One surveyed: a Power Cycle no longer erases your save, the off-die MiSTer build boots without the menu core, and 39 new audit findings are fixed or dispositioned. Built on **v2.8.4 "Tether"** — the MiSTer core's SDRAM build, made trustworthy: its controller now reads data on the edge the memory presents it (every off-die read would have been wrong on hardware, and only the new SDRAM timing constraints could see it), the power-up sequence and CAS-latency-3 reads follow the datasheet, the arbiter can no longer return the wrong byte or lose a write, the off-die bitstream builds from a script, both builds are swept and pinned at fitter seed 5, and the co-simulation ladder runs all 165 gates from a clean checkout. Built on **v2.8.3 "Rivet"** — the MiSTer core's reset, area and comments, measured: every reset is released on the clock that uses it and the timing analysis now checks each release, the CPU is about 4% smaller by two exact rewrites the fit report confirmed, four false comments are corrected, and the co-simulation ladder runs from a fresh checkout (164 of its 165 gates; the last needs a hand-built ROM no generator produces). **No hardware has run any bitstream.**

**Q: How accurate is RustyNES?**

A: AccuracyCoin 100.00% (147/147) at upstream `a4807f1`, since v3.7.3 (147/147 at `66e87112` from v3.6.2). The v3.1.0 re-sync to `f5f41dc2` (146/146) also showed that the 144/144 reported from v2.6.18 to v3.0.1 was overstated, because the older ROM's `Misaligned OAM behavior` fail path fell through to a pass and hid a real failure; v3.1.0 fixed it. Before it, the 2026-09 upstream re-sync grew the battery from 141 to 144 assigned tests, and v2.6.18 closed the last outstanding entry (`Advanced Sprite Evaluation :: Frozen OAM2 Increment`). That includes the two older upstream PPU tests ("ALE + Read", "Hybrid Addresses"), which the v2.0.3 2-cycle-ALE PPU-fetch promotion closed — `nestest` 0-diff, and the blargg / kevtris suites green, validated by a byte-identical commercial-ROM regression oracle. See [docs/STATUS.md](docs/STATUS.md) for the authoritative pass-count matrix.

**Q: How can I contribute?**

A: See [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines. We welcome code, documentation, testing, and design contributions.

**Q: Is RustyNES open source?**

A: Yes! RustyNES is licensed under the GNU GPL, version 3 (GPL-3.0-only). You're free to use, modify, and distribute it under the terms of that license (including making source available for derivatives).

### Technical Questions

**Q: What platforms are supported?**

A: Native Windows, Linux, and macOS, plus a WebAssembly / GitHub Pages browser build — all from one `winit` + `wgpu` + `cpal` + `egui` frontend.

**Q: What ROMs are supported?**

A: iNES and NES 2.0 ROM formats across **265 mapper families** (including expansion audio) plus the UNIF (`.unf`) container, the Famicom Disk System (real-BIOS boot), and Vs. System / PlayChoice-10 arcade hardware. Additional mapper families are added demand-driven; see [`to-dos/ROADMAP.md`](to-dos/ROADMAP.md).

**Q: Does RustyNES support [feature]?**

A: The feature set includes rollback netplay (2–4 players), RetroAchievements (opt-in), TAS movie record/playback, save-states, rewind, run-ahead, Game Genie + raw-RAM cheats, an egui debugger, Lua scripting, a TAS editor, HD packs, and shader/NTSC filters — plus native Android / iOS / Libretro builds. Check [`to-dos/ROADMAP.md`](to-dos/ROADMAP.md) for delivered milestones and forward directions.

**Q: Can I embed RustyNES in my project?**

A: Yes! The `rustynes-core` crate is designed to be embeddable. See the `rustynes-core` rustdoc (`cargo doc -p rustynes-core --open`) for the library API.

### Build and Installation

**Q: How do I build RustyNES?**

A: See [docs/dev/BUILD.md](docs/dev/BUILD.md) for detailed build instructions. Quick start:

```bash
git clone https://github.com/doublegate/RustyNES.git
cd RustyNES
cargo build --release --workspace
```

**Q: What are the prerequisites?**

A: Rust 1.101.0 (pinned in `rust-toolchain.toml`; `rustup` auto-installs it) and the `winit` + `wgpu` + `cpal` system libraries (libxkbcommon / wayland / alsa / udev on Linux; nothing extra on macOS/Windows). See [docs/dev/BUILD.md](docs/dev/BUILD.md) for platform-specific instructions.

**Q: Build is failing, what do I do?**

A:

1. Ensure you have Rust 1.101 or newer: `rustc --version`
2. Install the frontend system libraries (see [BUILD.md](docs/dev/BUILD.md))
3. Try a clean build: `cargo clean && cargo build --workspace`
4. Check [GitHub Issues](https://github.com/doublegate/RustyNES/issues) for known build problems
5. Ask for help in [Discussions](https://github.com/doublegate/RustyNES/discussions)

**Q: Can I use RustyNES on [my platform]?**

A: Check the [Platform Support](README.md#platforms) section in the README. If your platform isn't listed, ask in Discussions about porting feasibility.

### Usage Questions

**Q: How do I load a ROM?**

A: `cargo run --release -p rustynes-frontend -- path/to/rom.nes` (binary: `rustynes`), or launch with no ROM and use the File menu / F12 / drag-and-drop.

**Q: What are the default controls?**

A: See the [Controls Table](README.md#controls) in the README. Controls will be configurable in the settings.

**Q: Where are save files stored?**

A: Save files are stored in platform-specific directories following OS conventions. See [the save-states guide](docs/user-guide/save-states-and-rewind.md) for details.

**Q: Can I use a gamepad?**

A: Yes. USB gamepads auto-bind to player 1 (Xbox-style: South = A, West = B, Start, Back = Select, D-Pad) and are rebindable. Most standard controllers (Xbox, PlayStation, Switch Pro, etc.) work.

### Development Questions

**Q: How is the codebase structured?**

A: RustyNES is a Cargo workspace of `rustynes-*` crates (cpu / ppu / apu / mappers / core / frontend, plus netplay / cheevos / test-harness). See [ARCHITECTURE.md](ARCHITECTURE.md) for the complete architecture overview.

**Q: Where do I start if I want to contribute?**

A:

1. Read [CONTRIBUTING.md](CONTRIBUTING.md)
2. Check [good first issue](https://github.com/doublegate/RustyNES/labels/good%20first%20issue) labels
3. Ask in [Discussions](https://github.com/doublegate/RustyNES/discussions) what needs help

**Q: What coding standards does RustyNES follow?**

A: See [docs/dev/STYLE_GUIDE.md](docs/dev/STYLE_GUIDE.md) for detailed style guidelines. TL;DR: `cargo fmt` and `cargo clippy -- -D warnings`.

**Q: How do I run tests?**

A: See [docs/dev/TESTING.md](docs/dev/TESTING.md) for the complete testing guide. Quick start: `cargo test --workspace`

**Q: Where can I find reference documentation?**

A: The `docs/` folder contains comprehensive documentation covering CPU, PPU, APU, mappers, testing, and more. Start with [docs/DOCUMENTATION_INDEX.md](docs/DOCUMENTATION_INDEX.md).

---

## Reporting Issues

### Bug Reports

If you've found a bug, please [create an issue](https://github.com/doublegate/RustyNES/issues/new?template=bug_report.md) with:

- Clear description of the bug
- Steps to reproduce
- Expected vs. actual behavior
- System information
- ROM information (if applicable)
- Logs/screenshots

See the [bug report template](.github/ISSUE_TEMPLATE/bug_report.md) for the complete format.

### Feature Requests

For feature requests, please [create an issue](https://github.com/doublegate/RustyNES/issues/new?template=feature_request.md) with:

- Clear description of the feature
- Problem it solves
- Proposed solution
- Use cases
- Impact analysis

See the [feature request template](.github/ISSUE_TEMPLATE/feature_request.md) for the complete format.

---

## Response Times

This is a volunteer-driven project. Please be patient while waiting for responses:

- **Critical bugs**: 1-3 days
- **Bug reports**: 3-7 days
- **Feature requests**: 1-2 weeks
- **Questions in Discussions**: 1-7 days (community may respond faster)
- **Pull requests**: 3-14 days

---

## Code of Conduct

All community interactions must follow our [Code of Conduct](CODE_OF_CONDUCT.md). Please be respectful, constructive, and welcoming.

### Reporting Code of Conduct Violations

Report violations privately to: <parobek@gmail.com>

---

## Additional Resources

### Documentation

| Document | Description |
|----------|-------------|
| [README.md](README.md) | Project overview |
| [OVERVIEW.md](OVERVIEW.md) | Philosophy and goals |
| [ARCHITECTURE.md](ARCHITECTURE.md) | System design |
| [ROADMAP.md](ROADMAP.md) | Development plan |
| [docs/](docs/) | Complete documentation |

### External Resources

| Resource | Link |
|----------|------|
| **NESdev Wiki** | <https://www.nesdev.org/wiki/> |
| **NESdev Forums** | <https://forums.nesdev.org/> |
| **6502 Reference** | <https://www.nesdev.org/obelisk-6502-guide/> |
| **TASVideos** | <https://tasvideos.org/> |
| **RetroAchievements** | <https://retroachievements.org/> |

### Related Projects

RustyNES draws inspiration from:

- [Mesen2](https://github.com/SourMesen/Mesen2) - Accuracy and debugging
- [FCEUX](https://github.com/TASEmulators/fceux) - TAS tools
- [puNES](https://github.com/punesemu/puNES) - Mapper coverage
- [TetaNES](https://github.com/lukexor/tetanes) - Rust implementation
- [Pinky](https://github.com/koute/pinky) - PPU rendering

---

## Contact

- **GitHub Issues**: [Bug reports and feature requests](https://github.com/doublegate/RustyNES/issues)
- **GitHub Discussions**: [Questions and community chat](https://github.com/doublegate/RustyNES/discussions)
- **Email**: <parobek@gmail.com> (for security issues and private matters only)

---

**Thank you for using RustyNES! We're excited to have you in the community.**
