# Compatibility

What runs, what doesn't, and where the rough edges are.

## ROM file formats

| Format | Status | Notes |
|--------|--------|-------|
| iNES 1.0 (`.nes`) | Supported | Region defaults to NTSC (iNES 1.0 has no reliable region byte) |
| NES 2.0 (`.nes`) | Supported | Region byte respected; submapper byte respected for MMC1 / MMC3 / VRC2 / VRC4 / Mapper 34 / Mapper 71 |
| UNIF (`.unf`) | Supported | Board-name-keyed loader for dumps that predate a stable iNES mapper assignment |
| FDS (`.fds`) | Supported | Famicom Disk System — real-BIOS boot (user-supplied `disksys.rom`), read/write drive, multi-side, 2C33 audio |
| `.zip` archive | Supported | A single-ROM `.zip` is opened and the inner `.nes` / `.fds` is loaded directly |
| Soft patches | Supported | `.ips` / `.ups` / `.bps` patches are applied to a base ROM on load |

A file is identified as NES 2.0 when header byte 7 bits 2-3 equal `0b10`.
Otherwise it's parsed as iNES 1.0, and a few fields fall back to defaults
documented in `docs/cartridge-format.md`.

## Supported mappers

iNES mapper numbers handled (**265 mapper families**; the table below lists the
most common; the most popular set covers well over 95% of the licensed
library). Mappers are tracked in three accuracy tiers — Core, Curated, and
BestEffort — so the breadth count is honest about which families are
fully verified versus boot-smoke verified:

| iNES # | Name | Notable games |
|--------|------|---------------|
| 0 | NROM | Super Mario Bros., Donkey Kong, Excitebike, Galaga, Ice Climber |
| 1 | MMC1 | The Legend of Zelda, Metroid, Mega Man 2, Final Fantasy, Tetris |
| 2 | UxROM | Castlevania, Contra, DuckTales, Mega Man, Metal Gear |
| 3 | CNROM | Adventure Island, Arkanoid, Friday the 13th, Gradius |
| 4 | MMC3 | Mega Man 3-6, Super Mario Bros. 2 & 3, Kirby's Adventure, Battletoads |
| 5 | MMC5 | Castlevania III (US/PAL), Just Breed, Laser Invasion, Uchuu Keibitai SDF |
| 7 | AxROM | Battletoads (alt board), Marble Madness, R.C. Pro-Am, Wizards & Warriors |
| 9 | MMC2 | Punch-Out!! |
| 10 | MMC4 | Famicom Wars, Fire Emblem |
| 11 | Color Dreams | Crystal Mines, Menace Beach |
| 13 | CPROM | Videomation |
| 19 | Namco 163 | Several Japanese RPGs (Final Lap, Erika to Satoru no Yume Bouken) |
| 21 / 23 / 25 | VRC4 (and VRC2 b/c variants on shared IDs) | Wai Wai World 2, Akumajou Special, Ganbare Goemon series |
| 22 | VRC2a | Ganbare Goemon Gaiden |
| 24 / 26 | VRC6 | Akumajou Densetsu (JP Castlevania III), Madara, Esper Dream 2 |
| 34 | BNROM / NINA-001 | Deadly Towers (BNROM), Impossible Mission II (NINA-001) — limited automated test coverage; report issues if you hit them |
| 66 | GxROM | Doraemon, Dragon Power, Super Mario Bros. + Duck Hunt |
| 69 | Sunsoft FME-7 | Batman: Return of the Joker, Gimmick!, Hebereke |
| 71 | Camerica BF9093 | Bee 52, Big Nose Freaks Out, Linus Spacehead, MiG 29 Soviet Fighter |
| 75 | VRC1 | Ganbare Goemon!, Tetsuwan Atom |

The full list of 265 families, with the tier of each, is in
[`docs/mappers.md`](../mappers.md); v3.8.0 added 43 of them (all
BestEffort: multicarts, FDS-to-cartridge conversions, educational
cartridges, and MMC3, VRC4 and MMC1 relatives). If your ROM uses a mapper
that is not among them, it does not load, and the status bar says
"Failed to load ROM: mapper N is not yet implemented".

### Mapper-specific notes

- **MMC3** defaults to the **Sharp (MMC3A)** revision when the iNES
  header doesn't specify a submapper. This is required for Star Trek:
  25th Anniversary to work correctly. NES 2.0 submapper 1 selects
  NEC (MMC3B), submapper 2 stays Sharp, submapper 3 (MC-ACC clone) is
  treated as Sharp.
- **MMC5** supports banking, ExRAM modes 1 / 2 / 3, scanline IRQ,
  dual sprite/BG CHR for 8x16 sprites, 4-byte fill mode, ExGrafix
  extended attributes, and vertical split-screen. The MMC5 expansion
  audio (`$5000-$5015`) is supported (`mapper-audio` feature, default on).
- **VRC2 / VRC4** are dispatched through a shared implementation
  modelling the VRC4 superset. The submapper byte selects the
  pin-decoder variant. VRC2's missing IRQ counter is simply left idle.
  Since v3.8.0 boards with more than 256 KiB of CHR-ROM get the chip's
  ninth bank bit.
- **Four-screen cartridges** (a few cartridges, and every Vs. System
  cabinet) show all four screens since v3.8.0. Before, what a game drew on
  the two extra screens landed on the screen in view. If walls or scenery
  from another screen still show up, the file may not mark the extra
  memory: choose `FourScreen` as the mirroring in the ROM Database editor
  (**Tools → Game Data → ROM Database**). It works for every cartridge
  except those with screen memory of their own. On Android and iOS it is a
  setting of the game ("Four screens"), and in RetroArch the core option
  **Screen Memory → Four Screens**; restart the game after it.
- **MMC5A** — **View → Settings… → Emulation → MMC5A (mapper 5)** runs
  mapper 5 games on the later MMC5A chip, with its hardware timer. Off by
  default; no released game needs it.

## Mapper audio expansions

| Mapper audio | Status | Notes |
|--------------|--------|-------|
| VRC6 (3 channels: 2 pulse + sawtooth) | Supported | Akumajou Densetsu (Castlevania III JP) and friends |
| Sunsoft 5B (3 channels) | Supported | Gimmick!; at NESdev's level since v3.8.0 |
| Namco 163 (1-8 channels) | Supported | Several Japanese RPGs |
| MMC5 (2 pulse + raw PCM) | Supported (`mapper-audio`, default on) | Castlevania III JP, Just Breed, Laser Invasion |
| VRC7 (FM, 6 channels) | Supported | Lagrange Point — an emu2413 OPLL port (MIT); its FM music plays since v3.8.0, at NESdev's level |
| FDS (wavetable + envelope) | Supported | The 2C33 wavetable channel, played by FDS disk games and by the NSF/NSFe player; at NESdev's level since v3.8.0 |

## Regions

| Region | Status | Frame rate |
|--------|--------|------------|
| NTSC | First-class | 60.0988 Hz |
| PAL | First-class | 50.0070 Hz |
| Dendy | First-class | 50.0070 Hz |

The CPU, PPU, and APU have separate timing tables per region; you should
get correct gameplay speed, correct audio pitch, and the right scanline
count for any of the three. See [Display and audio](./display-and-audio.md)
for how the region is determined.

## Accuracy

RustyNES clears the headline accuracy bar: 100thCoin's **AccuracyCoin** suite
at **100.00% (147/147)** since v3.6.2, and on upstream `a4807f1` since v3.7.3 (146/146 from v3.1.0;
the 144/144 reported before that hid a masked `Misaligned OAM behavior` failure; the "ALE +
Read" and "Hybrid Addresses" gaps closed in v2.0.3), **nestest** with zero
golden-log diff over 8,991 instructions, and the entire blargg
`instr_test_v5`, `instr_misc`, `instr_timing`, `cpu_timing_test6`,
`cpu_interrupts_v2`, `ppu_open_bus`, `ppu_vbl_nmi`, `apu_test`,
and `apu_mixer` corpora, plus `mmc3_irq_tests` and the kevtris `mmc3_test_2`
sub-ROMs. Of the five `dmc_dma_during_read4` ROMs, three fail: a program that
reads the controller or the picture memory at the very moment a sampled sound
is fetched can see one wrong value too many. Releases up to v3.8.2 listed them
as passing, because their tests could not fail. A 60-ROM commercial-ROM oracle
and a 137-entry extended oracle are tracked byte-identically as
regression gates (the ROMs themselves are user-supplied, never shipped).

This accuracy was developed across the emulation engine's lineage — the
cycle-accurate master-clock scheduler, the unified DMA engine, and the
cpu_interrupts_v2 / MMC3-IRQ closures — and is re-measured on every release;
[`docs/STATUS.md`](../STATUS.md) carries the current release and its numbers.

### Remaining edge cases

The MMC3 interrupt-timing edge case this section used to describe,
`mmc3_test_2/4-scanline_timing`, passes all 13 sub-tests since v3.0.0. What
remains in the MMC3 suites is by design: RustyNES models the Sharp MMC3, so the
tests for the NEC revision (`6-MMC3_alt`) and the MMC6's alternate reload
behaviour (`6-MMC6`) do not pass. Every known approximation is listed in the
project's accuracy ledger (`docs/accuracy-ledger.md`).

If you find a game that misbehaves, please file an issue with the
exact ROM (sha256), the symptom, and ideally a save state at the
problem point — see the [GitHub issue
tracker](https://github.com/doublegate/RustyNES/issues).

## Other features and limitations

- **USB gamepads supported** — `gilrs` auto-binds an Xbox-style layout
  (South=A, West=B, Start, Back=Select, D-Pad); a second/third/fourth pad
  auto-binds to Players 2/3/4. Fully rebindable in the in-app input UI.
- **Recent-files menu** — **File → Open Recent** keeps an MRU list (up to
  10, persisted); you can also open a ROM via the file dialog (`F12`),
  drag-and-drop, or the command line.
- **Fullscreen** — `F11` (or **View → Fullscreen**) toggles borderless
  fullscreen; `Esc` leaves it. **View → Window Size** scales the game to
  1x–4x.
- **Up to four players** — Players 1 & 2 are standard; Players 3 & 4 are
  supported via the **Four Score** adapter (toggle it in the input modal;
  off by default). All four are keyboard- and gamepad-rebindable.
- **Vs. System + PlayChoice-10** — supported with RGB-PPU palettes;
  insert a Vs. coin with `F10`. Since v3.8.0 seven Vs. dumps start with all
  DIP switches off (their earlier settings had no documented source); set
  the switches in **Tools → Game Data → ROM Database** or in RetroArch's
  core options. [`docs/compatibility.md`](../compatibility.md) lists the old
  settings.
- **Rollback netplay** — 2–4 player GGPO-style rollback over UDP (native)
  and WebRTC (browser).
- **Movie recording (TAS)** — `.rnm` record/playback with save-state
  branching (`F6`/`F7`/`F8`). Movies record the emulation epoch (15 in
  v3.8.2) and are refused by a version that emulates differently; see
  [Save states and rewind](./save-states-and-rewind.md).
- **Ghost racing** (desktop) — **Tools → Ghost Race** races a
  recorded run beside yours; see [`docs/ghost-racing.md`](../ghost-racing.md).
- **RetroAchievements** — opt-in and native-only (built with the
  `retroachievements` feature).
- **Cheat support** — Game Genie codes and GameShark-style raw RAM cheats,
  both in the **Tools → Cheats…** panel, persisted per-ROM.
- **Mid-game ROM swap** — open a different ROM at any time via
  **File → Open ROM…** (`F12`), Open Recent, or drag-and-drop.
- **Video filters and shaders** — NES_NTSC composite, CRT / scanline,
  LMP88959 NTSC/PAL, hqNx / xBRZ, Bisqwit, a composable shader stack with
  a CRT preset bank, `.pal` palette loading, and an HD-pack loader.
- **Lua scripting** — a Lua 5.4 engine (`docs/scripting.md`) for memory
  peek/poke, breakpoint / symbol hooks, input injection, and TAStudio
  automation.
- **Debugger and TAS tooling** — a Mesen2-class debugger (breakpoints,
  watchpoints, hex editor, RAM search, trace logger, event viewer, memory
  compare, symbol-file loading) and the TAStudio piano-roll editor with
  `.rnm` / `.fm2` / `.bk2` movie interop.
- **NSF / NSFe player** — play NES sound files directly, with a built-in
  EQ and waveform scope. Since v3.8.0 it follows the format's page: expansion
  chips sound under run-ahead, the header's play speed is kept, and PAL tunes
  play at PAL pitch.
- **Extra peripherals** — Zapper, Power Pad, Family BASIC keyboard,
  SNES mouse, Arkanoid paddle (both ports), and turbo / autofire.
- **Other platforms** — a WebAssembly build runs in the browser at
  <https://doublegate.github.io/RustyNES/>, and an Android app (touch +
  hardware controllers, SAF ROM library, save-states, netplay) can be
  built from `android/` as a sideload APK (no APK is attached to the
  GitHub Releases).

## See also

- [Troubleshooting](./troubleshooting.md) — what to do when a specific game misbehaves
- [Display and audio](./display-and-audio.md) — region detection details
- [Save states and rewind](./save-states-and-rewind.md) — slot file format compatibility
