# RustyNES — User Guide

End-user documentation for running NES games with the `rustynes` binary.

If you've used Mesen, Nestopia, or FCEUX before, the model here will be
familiar: one ROM per window, cycle-accurate emulation, a menu bar and
status bar framing the picture, F-key save states, hold-to-rewind, and a
debugger and tool panels that open
directly as windows from the menu bar. Settings live in a TOML file under your OS's standard
config directory (and most of them are also reachable from View → Settings…).

New in v3.8.3 "Straightedge": quitting, closing a game or opening another asks first if something
would be lost (see the [Menu reference](./menus.md)); the Datach games share their adapter's memory
([File locations](./file-locations.md)); and movies, shared races and netplay partners of v3.8.2
are refused, because the emulation has been corrected
([Save states and rewind](./save-states-and-rewind.md)).

New in v3.8.2 "Fairlead": "Find my character", "Mark my character" and two keys for ghost races (`[` and `]`),
four screens by hand on phones and in RetroArch, a rewind limit in MiB, and
RetroAchievements hardcore that needs a login. See
[Ghost racing](../ghost-racing.md), [Configuration](./configuration.md) and
[Troubleshooting](./troubleshooting.md).

New in v3.8.0 "Slipstream": race a recorded run as a translucent ghost, and
same-seed and daily challenges (**Tools → Ghost Race**, desktop only; see
[Ghost racing](../ghost-racing.md)); two new **Settings → Emulation** switches;
and a status-bar notice, "Saving is off: load the game again", while a game
runs on save memory that is not yours (see the
[Menu reference](./menus.md#status-bar)).

If you're a developer or contributor looking for implementation specs (CPU,
PPU, APU, scheduler, testing strategy, etc.), see the rest of [`../`](../index.md)
instead. This subdirectory only covers running the emulator.

## Table of contents

| Page | What it covers |
|------|----------------|
| [Getting started](./getting-started.md) | Install, system requirements, first launch, loading a ROM |
| [Controls](./controls.md) | Default keyboard layout + how to rebind keys |
| [Menu reference](./menus.md) | What every menu-bar / status-bar / Settings entry does, including the Ghost Race window |
| [Configuration](./configuration.md) | The `config.toml` schema, every key documented with defaults |
| [Save states and rewind](./save-states-and-rewind.md) | F1 / F4 / F5, the 8 slots per ROM in the menu, where files live |
| [Analysis tools](./analysis-tools.md) | Latency Oracle, RAM Atlas, Pixel Provenance, Audio Provenance, Divergence Lens — what each answers, and what it will not claim |
| [Debugger](./debugger.md) | The Debug-menu panels: CPU, PPU, OAM, APU, memory, mapper, input panels, fps counter |
| [Display and audio](./display-and-audio.md) | NTSC filter, aspect ratio, audio sample rate, region detection |
| [Compatibility](./compatibility.md) | Supported mappers, known accuracy gaps, ROM-format support |
| [Troubleshooting](./troubleshooting.md) | FAQ: no audio, wrong fps, black screen, save state errors |
| [File locations](./file-locations.md) | Per-OS paths for config, saves, movies and ghost-race runs |

## Quick reference (cheatsheet)

| Key             | Action |
|-----------------|--------|
| Arrow keys      | D-pad |
| Z / X           | A / B |
| Enter           | Start |
| Right Shift     | Select |
| Space           | Pause / Resume |
| F1 / F4         | Save state / Load state (active slot) |
| F2 / F3         | Reset / Power cycle |
| = / - / 0       | Speed up / down / reset (emulation-speed presets) |
| F5 (hold)       | Rewind |
| F6 / F7 / F8    | TAS movie record / play / branch |
| F9 / F10        | Swap FDS disk side / Insert Vs. coin |
| F11             | Fullscreen |
| F12             | Open ROM |
| M               | Toggle the menu bar |
| `~` (Backquote) | Toggle the status-bar `RetroAchievements` read-out between compact and long form |
| Esc             | Quit (or exit fullscreen) |

All keys are rebindable. See [Controls](./controls.md) and the
[Menu reference](./menus.md).

## A note on ROM legality

RustyNES does not ship commercial Nintendo ROMs and will not. Use only
ROMs you have legally obtained — your own cartridge dumps, or homebrew /
public-domain ROMs from sources such as the [NESdev wiki test ROM
collection](https://www.nesdev.org/wiki/Emulator_tests).

If you don't have a way to dump your own cartridges, the homebrew scene
has produced a sizeable library of free, original games.
