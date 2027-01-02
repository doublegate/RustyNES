# Frontend

**References:** Phase 1 frontend stack decision (`winit + wgpu + cpal + egui`); `ref-docs/research-report.md` §Frontend (Rust ecosystem).

## Purpose

Implement the user-facing application in `crates/rustynes-frontend`: the windowing, rendering, audio, input, and debugger UI. The binary is named `rustynes`.

## At a glance

![Blueprint of a frame's path in the desktop app: input event, SharedInput, the emulation thread's late latch, Nes::run_frame under the EmuHandle lock, the EmuFrame event, the short framebuffer copy, shader passes and egui, present; and the audio path from the APU through drain_audio, the resampler and the lock-free ring to the cpal callback; with the egui lock rule and the #799 longest wait (20.1 s in v3.7.6, one to four turns now)](images/frontend/frontend-blueprint.png)

*Blueprint drawn as SVG by the agy CLI from a fact sheet written from the code
(`images/frontend/src/`), every label checked against it.*

The same crate builds the desktop application and the browser build; the
Android and iOS apps and the libretro core are other hosts over the same core.
What each has, from the cfg and feature gates (`crates/rustynes-frontend/src/lib.rs`,
`Cargo.toml`): the desktop release binary is built with the `full` feature
(RetroAchievements, Lua scripting, HD packs, A/V recording, the debug hooks), and
the hosted browser build with the default features only.

| Feature | Desktop (release, `full`) | Browser (hosted build) | Android / iOS | libretro |
| --- | --- | --- | --- | --- |
| Ghost racing, same-seed and daily challenges | yes (online part: `race-online`, default) | no (`race` is native-only) | no | no |
| Rollback netplay | yes: direct UDP by address and port, two to four players | yes: WebRTC through the hosted lobby, by room code | the bridge has it (`np_host`, `np_join`, room codes); see [`android.md`](android.md), [`ios.md`](ios.md) | RetroArch's own netplay |
| Watching a match | yes: Spectate, directly or through the relay ([Netplay and watching](#netplay-and-watching-from-the-players-side)) | no | no | no |
| TAStudio and its branch tree | yes | yes (not gated) | iOS has a TAStudio view; Android no | no |
| Lua scripting | yes (`scripting`) | no (the `script-wasm` engine is off by default) | see the mobile docs | no |
| RetroAchievements | yes, hardcore included (`retroachievements`) | no (`browser-cheevos`, casual-only, is off by default) | the bridge has it (`ra_*`); see the mobile docs | through RetroArch |
| HD packs | yes (`hd-pack`) | no (native-only) | the bridge loads them | no |
| Command-line tools (`hazards`, `test-rom`, `dump-check`, `stems`, `nsf-rip`, `patch-regress`) | yes | no (the wasm `main` is a shim) | no | no |
| Saves | `.sav` files beside the config | `IndexedDB` ([the browser build](#the-browser-build)) | app storage | RetroArch's |

## Stack

| Concern | Crate | Notes |
|---------|-------|-------|
| Window + event loop | [winit](https://github.com/rust-windowing/winit) | Linux (X11/Wayland), macOS (AppKit), Windows (Win32), Web (`wasm-winit` / `wasm-canvas`) |
| GPU rendering | [wgpu](https://github.com/gfx-rs/wgpu) | WebGPU API; Vulkan/Metal/D3D12/GLES backends |
| Audio output | [cpal](https://github.com/RustAudio/cpal) | Cross-platform PCM stream |
| GUI shell + overlays | [egui](https://github.com/emilk/egui) 0.38 + `egui-wgpu` | The always-on desktop shell (menu bar / status bar / settings) **and** the toggleable debugger panels |
| Gamepads | [gilrs](https://gitlab.com/gilrs-project/gilrs) | XInput, evdev, GameController.framework (native) |
| File dialogs | [rfd](https://github.com/PolyMeilex/rfd) | Native open/save dialogs |
| Config paths | [directories](https://github.com/dirs-dev/directories-rs) | XDG / Apple / Windows |

The frontend is a polished desktop application, not a bare emulator window:
egui runs **every frame** to draw an always-on menu bar + status bar +
tabbed settings window over the NES image, with the deep CPU/PPU/APU/memory
debugger panels layered on top only when toggled. The threading model
(below) keeps the emulator off the winit event-loop thread so UI, file I/O,
and GPU submit never disturb emulation cadence.

## Command-line interface (native, v1.4.0 Workstream H)

The native binary uses a [clap 4](https://github.com/clap-rs/clap) `Command`
(`src/cli.rs`) rather than a hand-rolled argv loop. It preserves the historical
contract: `rustynes <ROM>` loads and runs a ROM; a missing ROM file exits 1; a
bad argument exits 2 (clap's usage-error code). clap auto-provides
`-h`/`--help`/`-V`/`--version`, styles `--help` with ANSI accents
(`Command::styles`), honours `NO_COLOR` / `--color <auto|always|never>`, and
appends a colored "Examples" + "Keyboard" footer (`color-print`'s `cstr!`).

| Invocation | Behavior |
|------------|----------|
| `rustynes <ROM>` | Load and run the ROM. |
| `rustynes` (no args) | v3.7.2: opens the window with no ROM loaded (the "bare launch"), the same state File > Close ROM leaves; load one from the File menu, F12 or drag-and-drop. Until v3.7.2 it printed help and exited 2. `--splits` / `--memif` without a ROM exit 2. |
| `rustynes --help` / `-V` | clap-styled help / version (exit 0). |
| `rustynes help [<topic>]` | Topic help (see below). |
| `rustynes completions <bash\|zsh\|fish\|powershell>` | Print a shell-completion script (`clap_complete`). |
| `rustynes verify <MOVIE> --rom <ROM>` | Replay an attested movie headless (`docs/pixel-provenance.md`). |
| `rustynes dump-check <ROM> [--dat F] [--nes20db F] [--frames N]` | v3.5.0: a dump's verification report (`docs/dump-check.md`); exit 0 clean, 4 findings, 1 error. |
| `rustynes stems <ROM> [--out DIR] [--frames N \| --movie M] [--rate HZ] [--filter M] [--bios F]` | v3.6.0: one WAV per channel, the expansion chip and the mixer's interaction term, beside the mix they sum to (`docs/audio-stems.md`); exit 0 written, 4 the mix check failed, 1 error. |
| `rustynes nsf-rip <ROM> [--out F.nsf] [--frames N \| --movie M] [--name T] [--artist T] [--copyright T]` | v3.6.0: propose a game's music driver and write a verified NSF (`docs/audio-stems.md`); exit 0 done, 4 no driver / not imageable / not verified, 1 error. |
| `rustynes patch-regress <ROM> <PATCH> <MOVIE> [--pins TOML]` | v3.7.0: replay a movie recorded on the clean ROM on it and on the BPS-patched ROM, and report the first frame after which they differ and why: a RAM address with both values, else a pixel, else the cycle count (`docs/live-patch-recorder.md`); `--pins` checks the RAM-pin sidecar against the patch's metadata and applies it on the patched side, and a patch that names a sidecar is refused without it; exit 0 no divergence, 4 a divergence reported, 1 an error. |
| `rustynes hazards <ROM> [--frames N] [--seeds K] [--movie M] [--json] [--json-out FILE] [--epoch N]` | v3.8.0: the first read whose result depends on the power-on state: uninitialised RAM, open bus or clock alignment (`docs/hazards.md`); exit 0 none, 4 found, 6 another emulation epoch, 1 error. |
| `rustynes test-rom <ROM> [--script L] [--golden G [--bless [--check-at N,...]]] [--frames N] [--movie M] [--out DIR] [--epoch N]` | v3.8.0: Lua assertions and picture/audio goldens for a homebrew project's CI (`docs/homebrew-ci.md`); exit 0 passed, 4 a check failed, 6 another emulation epoch, 1 error. |

### Bare launch and the desktop app_id (v3.7.2)

`rustynes` with no ROM argument opens the window on the always-on egui shell
with no cartridge. The decision is the pure `Cli::windowed_launch` (`cli.rs`),
which returns `WindowedLaunch::Rom(path)` or `WindowedLaunch::Empty`, or a
usage error (exit 2) for `--splits` / `--memif` without a ROM, naming the flag
given: both time a run from its first frame, and with no ROM there is no run.
`main.rs` maps `Rom` onto `app::run_with(&Path, &SpeedrunOptions)` (unchanged)
and `Empty` onto `app::run_without_rom()`, which takes no speedrun options at
all; both drive the same private event-loop helper.

`App::new` and `App::new_without_rom` share one constructor,
`App::new_native(startup: Option<StartupRom>, config: Config, config_path:
Option<PathBuf>, data_dir: Option<PathBuf>)`. The `StartupRom` (path,
bytes after zip / bundle / soft-patch, label, bundle) is the single record of
whether the session started with a ROM, kept as `startup_rom_path`; every
startup decision reads it, never `rom_bytes.is_empty()`. So a supplied ROM
that is empty or invalid still reaches `start_nes` and fails there with its
reason (for a 0-byte file, "rom is truncated"), as in v3.7.1, and only a true
bare launch opens the shell. The bare state is exactly what File > Close ROM
(`close_rom`) returns to: empty ROM bytes and label, no `Nes` in the core, and
a black present frame. The frame is staged in both halves, RGBA zeros and the
palette-index half at `0x0F`, and re-staged by `on_gfx_ready` once the `Gfx`
can say whether an index consumer (the Bisqwit NTSC filter, an index-reading
shader stack) is active, so a persisted Bisqwit config shows black rather than
index 0's gray. `on_gfx_ready` spawns the emulation thread idle and skips
`start_nes`; `pace_frames` keeps the shell redrawing at ~30 Hz, and the first
ROM arrives through `load_rom_from_path` (File menu, F12, drag-and-drop).

A menu load that finds no console installed (the first ROM after a bare launch
or after Close ROM) calls `resolve_pacing` itself, after the install has set
`frame_duration` and before `set_has_rom(true)` lets the thread produce. The
startup path's `resolve_pacing` lives in `finish_start_nes`, which a bare launch
never reaches, so before this the first game kept the constructor's
`Wallclock` placeholder whatever `[graphics] pacing_mode` said. A reload over a
running game keeps its regime unless the new game runs at another rate, and is resolved
anew then (v3.8.3): a PAL game loaded after an NTSC one on a 60 Hz display kept one frame
per refresh, a fifth too fast. The game-database overlay directory
is configured on both constructor paths, so a menu-loaded ROM sees the same
overlay a command-line ROM would. The window title is plain `RustyNES` with no
ROM (also after Close ROM) and `RustyNES - <game>` with one.

The subcommands that read a cartridge (`verify`, `speedrun`, `dump-check`,
`patch-regress`, `stems`, `nsf-rip`, `hazards`, `test-rom`) declare it as a
required clap argument, so clap refuses them without one (exit 2). `cli::tests` pins that and the
launch decision; `app::tests` builds `App`s from `Config::default()` with no
data directory (no display, GPU or audio) to pin the bare state, the 0-byte
startup ROM, first-load pacing and Close ROM.

Every native window (the main one and each detached tool window) carries the
desktop application ID `rustynes` (`desktop_integration::DESKTOP_APP_ID`, also
re-exported as `app::DESKTOP_APP_ID`): the Wayland `xdg_toplevel` app_id and
the X11 `WM_CLASS`, set by `desktop_integration::with_desktop_app_id` through
both `WindowAttributesExtWayland::with_name` and
`WindowAttributesExtX11::with_name`. `src/desktop_integration.rs` states the
platform predicate once (winit 0.30's own Wayland / X11 condition: unix, not
Apple, Android, Emscripten or Redox) around the real implementation, and once
negated around an inert one, so callers never repeat it; on every other target
the helpers are the identity and the capture a no-op. The MAIN window also
hands back the launcher's startup-notification token, which is what
`StartupNotify=true` in the desktop entry asks for: it activates the new
window and ends the launcher's busy cursor. The token (`XDG_ACTIVATION_TOKEN`
on Wayland, `DESKTOP_STARTUP_ID` on X11) is read AND removed from the
environment by `desktop_integration::capture_launch_activation_from_env()`, an
`unsafe fn` whose `# Safety` contract is that no other thread exists, called in
an `unsafe` block as the first statement of `main`. An empty or non-UTF-8 token
is removed but never handed to winit. Removing an environment variable is only
sound while the process is single-threaded, and by window creation the
`RetroAchievements` HTTP worker may already be resolving a host (libc reads
the environment there). The captured tokens wait in a process-wide slot until
`create_window` takes the one for the backend the event loop chose (from the
display handle) and passes it through winit's
`WindowAttributesExtStartupNotify::with_activation_token`.

**Tests never touch user data.** A unit-test `App` is built by
`App::new_native(startup, Config::default(), None, None)`: no config
destination (`App::config_path`, which every settings write in `app.rs` goes
through via `save_config`) and no data directory (battery saves, cheats, RA
progress). Under `cfg(test)`, `Config::save` and `Config::load_or_default`
panic unconditionally (whether or not a home directory resolves) instead of
touching `~/.config/rustynes/config.toml`, and `Config::default_data_dir`
returns `None`, so any unit-test path that still reaches a user location fails
loudly. (A round-1 test reached `Config::save` through `load_rom_at`'s
Recent-ROMs update and overwrote a developer's config.) In unit tests
`Config::default_path()` is also `None` unless `RUSTYNES_CONFIG_DIR` is set, so
a test cannot obtain the real path and write it some other way. `cfg(test)`
does not
reach integration tests or doc-tests, and on Windows `directories` ignores
`HOME`, so CI's test steps also run through `scripts/ci/isolated-home.sh`,
which gives each step a fresh `mktemp -d` home and sets `RUSTYNES_CONFIG_DIR` /
`RUSTYNES_DATA_DIR` (below), honoured on every platform.

The app_id must equal the shipped
`assets/RustyNES_Icon_Pack/linux/rustynes.desktop`'s `StartupWMClass`, which a
test reads at run time from `CARGO_MANIFEST_DIR` (not `include_str!`, which
would reach outside this publishable crate's package). That entry (copied into
the Linux release archive by `release.yml`, generated by `generate_icons.py`)
carries `Exec=rustynes %f`,
`MimeType=application/x-nes-rom;application/x-fds-disk;`, `StartupNotify=true`
and `StartupWMClass=rustynes`.

Help topics (`controls`, `hotkeys`, `gamepad`, `features`, `mappers`, `config`,
`scripting`, `netplay`, `about`) come from a single structured registry
(`cli::HELP_TOPICS`) kept in sync with this doc, the README, and the in-app
"Keyboard Shortcuts" window — so the CLI help and the docs can't drift. A
registry-completeness test guards every topic.

`rustynes help` with no topic on a TTY (or `rustynes help --interactive`)
launches a full-screen [ratatui](https://github.com/ratatui/ratatui) +
crossterm browser (`src/help_tui.rs`): a left topic list, a scrollable colored
content pane, `/` search, and arrow/Tab/PgUp-Dn/Home-End nav (`q`/`Esc` quit).
It is behind the **default-on `help-tui`** cargo feature (a minimal build can
drop it with `--no-default-features`). When stdout is **not** a terminal (piped
output / CI), or the feature is off, it falls back to the static styled topic
page, so `rustynes help mappers | less` never blocks on a TUI.

All of this is **native-only**: the wasm `main` is an empty shim, and the clap /
clap_complete / color-print / anstyle / ratatui dependency cluster lives in the
`[target.'cfg(not(target_arch = "wasm32"))'.dependencies]` table, so the wasm
build and its size budget are unaffected. There is **zero determinism surface**
— everything runs before any emulation begins.

## Threading model (native, default `emu-thread`)

On native builds with the default-ON `emu-thread` feature, single-player
frame production runs on a **dedicated emulation thread** (`emu_thread.rs`),
not the winit thread:

- `App.emu` is a shared `Arc<Mutex<EmuCore>>` (`crate::emu::EmuHandle`). The
  emu thread owns the pacer, run-ahead, and the `Send` audio producer; it
  holds the lock only for the brief latch+produce region of each frame, then
  pings the winit loop with `AppEvent::EmuFrame`.
  The mutex is not fair, so between two turns the emulation thread lets a thread that
  waits for it go first (`EmuHandle::let_waiters_in`, v3.8.0): where no pacing sleep
  comes between two frames, the window could otherwise wait for thousands of them.
- A **breakpoint** stops the thread at once (v3.8.2): the hit is stored in
  `EmuControl::note_break` under the lock the frame ran with, and the thread runs no
  frame while it is there. Its wakeup is posted even when fast-forward has one
  pending. The winit thread (`App::deliver_break_stop`) pauses, opens the CPU panel
  and only then releases the thread, so nothing runs between the hit and the pause.
  Before v3.8.2 the thread discarded the hit, and breakpoints paused the game only
  in builds without `emu-thread` and in the browser. The next produce finishes the
  frame the breakpoint split (`EmuCore::split_frame`): to a movie, its attestation
  and the history viewer the two calls are one frame, with the input it began with. An
  A/V recording keeps the first part's sound until the frame is finished, and
  RetroAchievements counts no frame at the stop. A netplay session switches
  breakpoints off (`emu::force_stock_timing`): it runs whole frames, in step with its
  peers. The list stays.
- The winit thread services window events, builds + submits egui, and
  presents — it takes the emu lock only briefly (input commands, the
  framebuffer copy for the debugger-hidden present path, the per-frame RA
  drive on the RA build). Neither thread blocks the other on I/O or present.
- It reads inputs from a lock-free `SharedInput` (published by the winit
  thread on every input event + gamepad pump) so the late input latch
  survives the thread split. What holds when the thread starts, and when a game is
  installed, is published before a frame can run (v3.8.3): a saved RetroAchievements
  login begins hardcore before there is a thread, whose first frame ran with cheats.
  Mouse motion in it is a sum that one frame takes from (`SharedInput::take`), at most
  one report's worth; it was a value a second publish replaced and every frame of a
  fast-forward or a catch-up played again.
- **Netplay runs synchronously on the winit thread** (it owns the
  `UdpSocket`); while a session is active the emu thread is paused so the two
  never both drive the core. **RetroAchievements stays on the winit thread**
  (`rc_client` is single-threaded C), and evaluates every frame the emulation thread has
  finished, one by one and in order (v3.8.3, `ra_frames.rs`). While a game's achievements
  are loaded each such frame leaves a copy of work RAM and `$6000-$7FFF` (10 KiB) under
  the lock it ran with, and the value of every other address (a register, ROM in a bank)
  that an evaluation has read before; the first time one is read, it is from the console as
  it is by then. A rewind step, a frame a breakpoint stopped inside and a race
  waiting for its ghost leave none. Before, one wakeup was one evaluation of whatever was
  in memory by then: frames caught up in one turn counted once, a value that stood for a
  single frame could be missed, and rewinding counted as playing. At most 600 frames wait
  (ten seconds, 6 MB); past that the oldest are given up. Their HTTPS and WebSocket traffic
  does not run there: the lobby signalling, the spectate relay,
  `rc_client`'s server calls and the badge downloads run on the
  `netplay-signal`, `netplay-edge`, `ra-http` and `ra-badge` worker threads,
  reached by channel, and the ghost race's challenges on a `rustynes-race`
  worker, with the search for a player's character on `rustynes-find` ([`architecture.md`](architecture.md#concurrency-model)).
- **A loaded console is configured before it is installed (v2.9.8).** The emu
  thread produces whenever it can take the lock while `has_rom` is set, and on a
  ROM-to-ROM load `has_rom` is still set from the previous game. So every
  power-on setting -- APU channel mask, gain and filter model, OAM decay, PPU
  revision, power-up palette, power-on RAM fill, fast dot path, console model,
  palette, Port-2 device -- and the persisted cheats go onto the new `Nes`
  through `configure_console` / `load_rom_cheats` BEFORE `EmuCore::set_nes`, and
  the overclock and raw cheats are set under the install lock. Both load paths
  (`load_rom_from_path`, `finish_start_nes`) and both consoles of a Vs. cabinet
  follow this. Until v2.9.8 the settings were pushed after the install, one lock
  at a time (with the HD-pack load in between on a menu load), so the thread
  could run frames without them and `set_power_on_ram` then rewrote work RAM
  under a running game. A **Power Cycle** re-applies the same configuration
  under its own lock. Since v2.9.8 `Nes::power_cycle` itself keeps every
  setting the PPU and APU hold across their rebuild (OAM decay, fast dot path,
  custom palette, overclock scanlines, filter model, mask and gain), so what
  the re-application still does is re-attach the device the cold boot unplugs
  (the per-frame input latch re-attaches it too) and put the player's
  configuration under a running movie's options; before v2.9.8 those settings
  were lost in the cycle and it re-pushed only the mask and gain. A Vs.
  `DualSystem` cabinet is cycled as a whole (`VsDualSystem::power_cycle`,
  which re-installs the cabinet wiring the consoles' rebuilt mappers lose)
  and each console then configured the same way, a movie's options last;
  until v2.9.8 the Power Cycle did nothing to a cabinet.
  While a movie records or plays, the Power Cycle then applies the movie's
  `HardwareOptions` on top (`MovieUi::held_options`, power-on fills
  included), so the movie's options still win, as `MovieUi::before_frame`
  makes them win every frame. A ROM load adds no such step: the per-frame
  re-assertion overrides every movie-recorded setting `configure_console`
  touches except the two power-on fills, which on a load take the player's
  values exactly as they did before v2.9.8. **Reset** needs nothing: it keeps the PPU, the APU and the
  stored knobs.
  Pinned by `every_load_path_configures_the_console_before_installing_it` and
  `configure_console_restores_what_a_power_cycle_drops`.
- Best-effort priority elevation runs on the emu thread, per thread and
  never for the process. Linux: SCHED_RR → `nice` → `PR_SET_TIMERSLACK`,
  degrading silently without the `realtime` rlimit. Windows (v3.5.0):
  `SetThreadPriority(THREAD_PRIORITY_ABOVE_NORMAL)`, one step above normal and
  below the MMCSS audio thread. macOS (v3.5.0): QoS class
  `USER_INTERACTIVE` via `pthread_set_qos_class_self_np`, short of the Mach
  real-time policy Core Audio's thread uses. Each logs its outcome once on
  stderr. No test can observe an OS scheduler class: the Windows and macOS
  variants are type-checked for their targets in CI and confirmed by hand
  on those systems (the stderr line says which outcome applied).

**Measured (#799, v3.8.0).** std's mutex is not fair: a thread that unlocks and
locks again at once nearly always wins against one that has to be woken, and the
window takes the lock about six times for a redraw. Where no pacing sleep came
between two frames, the longest wait for one lock was 20.1 s in v3.7.6 in
fast-forward (24.8 s just before the change, 7.6 s for a race in fast-forward,
1.0 to 1.6 s on a machine that is behind). With the hand-over it is one to four
turns: `EmuHandle::lock` counts the threads that wait, and the emulation thread,
at the top of a turn and without the lock, sleeps 50 µs at a time while one does,
for 5 ms at most; with nobody waiting it costs one load (3.87 ms a turn before and
after). The record is in [`performance.md`](performance.md).

**The egui rule.** Never hold the emulator lock inside the egui closure. A panel
that needs emulator state copies it under a short lock before the egui pass and
releases it; the closure works on the copy. A guard held across the egui pass
would block the emulation thread for the whole UI build and, because the mutex is
not reentrant, deadlock as soon as a panel called a helper that locks.

**The one exception, and its rule (v3.8.2, S3.6, `after_ui.rs`).** While a panel is
open that reads or edits the live console (the debugger's chip panels, Cheats, the
ROM Database, the analysis tools), the pass does hold the lock: that is the
`needs_nes` branch below. So a pass never opens a file chooser and never writes a
file. A panel queues the work with whatever it needs copied out of the console, and
`App::run_after_ui` does it from `about_to_wait`, and once more when the event loop
has ended, when no pass runs and nothing holds the lock: a chooser and what follows
it on a thread of its own, so that the window goes on too (on macOS, which allows a
chooser on the main thread only, inline); short writes on the window's thread, in the
order asked for; `config.toml` once however many controls asked. A setting still being
dragged, and a file the player has already chosen, are finished before the program
ends (at most 20 seconds, then a message); a chooser still open then is dropped.

What follows from the work is asked for together with it and runs in one place,
`App::run_after_ui` again, whichever windows are open by then: `Panels` hands it the
panels' state, the settings and the console. Each outcome says whose it is (`For`).
One that belongs to a game reaches that game only, and what is queued is done before
the game changes. What the write decides waits for it: an edit in the ROM Database
reaches the running game when it is in the file, and one the file refused does not.
While a chooser is open whose file will replace what a section shows (a header, a
palette, a shader stack), that section takes no edits; the watch list does, and keeps
them. Until v3.8.2 nine choosers and every settings, cheat, per-game and
trace write in those panels ran inside the pass, and the game stood still for as
long as the player browsed. Debug builds refuse the old way: the pass is marked, and
a chooser or an atomic write inside it is a failed assertion.

<!-- Diagram source: images/frontend/threading.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/frontend/threading-dark.svg"><img src="images/frontend/threading-light.svg" alt="The native threading model. Input: the window thread&#x27;s input events and gamepad pump write SharedInput (lock-free), which the emulation thread latches late, paced by its pacer. Nes::run_frame (plus run-ahead) runs under the EmuHandle lock; an EmuFrame event starts the video path (the window thread takes a short lock and copies the framebuffer, shader passes and the egui shell draw on the copy, then present) and the audio path is the SPSC sample ring read by the cpal callback"></picture>

What follows a frame waits for its end (v3.8.3): the speedrun timer and memory export, the
raw RAM cheats and the lag-frame count skip a frame that a breakpoint has stopped inside,
and run once when it is finished. An edit made in the debugger while the game stands there
waits less: it goes in when the game goes on, before the rest of that frame, on Resume as on
Frame Advance.

A frame's path: the window thread publishes input to `SharedInput`; the
emulation thread, paced, latches it as late as it can, runs the frame (and any
run-ahead frames) under the lock, pushes the samples to the ring and sends
`EmuFrame`; the window thread copies the framebuffer under a short lock, runs the
shader passes and the egui shell on its copy, and presents.

`cargo run --no-default-features` keeps the synchronous path (the emulator
runs on the winit thread) for A/B comparison. The browser builds
(`wasm-winit` / `wasm-canvas`) always run on the single main thread, driven
by `requestAnimationFrame`.

### The `full` maximal-native build (`cargo full-run`)

For the most fully-featured desktop binary in one command, the frontend has an
opt-in **`full`** feature that aggregates the maximal NATIVE feature set —
`retroachievements`, `scripting`, `script-ipc`, `hd-pack`, `debug-hooks`, and
`av-record` — additively on top of the `default` set. Two cargo aliases in
`.cargo/config.toml` are the "cargo --full equivalent":

```bash
cargo full-run path/to/rom.nes   # run the maximal native binary
cargo full-run --fullscreen rom.nes  # the `full-run` alias ends in `--`, so flags/args forward to the binary
cargo full-build                 # = build --release -p rustynes-frontend --features full
```

WASM-only features are deliberately excluded because `full` targets a native
binary: `script-wasm` is wasm-only *and* mutually exclusive with `scripting`
(piccolo vs. mlua), and `browser-cheevos` / `wasm-canvas` are browser-only. The
emulation core is unchanged (`hd-pack` / `debug-hooks` only forward to the
off-by-default `rustynes-core` telemetry, proven byte-identical), so
AccuracyCoin is unaffected.

**Since v2.9.7 the release binaries ARE the `full` build** (maintainer decision,
2026-09-30): `release.yml` passes `--features full`, one archive per platform
under the same name as before, and `scripts/pgo/run.sh` builds the
PGO-optimized Linux asset with the same features (`PGO_FEATURES`, default
`full`). The Cargo `default` set does not change, because `full` is
native-only: a plain `cargo build` and the wasm build keep today's defaults.
CI's `full-build` job compiles `full` on macOS and Windows on every ready PR.
Before it, `full` had been linted and tested on Linux only, so the release job
would have been its first build on those two.

## Run loop

`App` implements winit's `ApplicationHandler<AppEvent>`. Frame *production*
and frame *presentation* are decoupled: the emulation thread produces frames
on its own pacer (display-sync / vrr / wallclock — see below) and pings the
winit loop with `AppEvent::EmuFrame`; `RedrawRequested` only **presents** the
latest produced framebuffer plus the egui shell. The display can therefore
re-present the same frame (compositor throttling) without stalling
emulation, and emulation can run ahead without waiting on vsync.

```rust
fn main() {
    let event_loop = EventLoop::with_user_event().build()?;
    event_loop.run_app(App::new())?;        // window, wgpu surface, cpal stream,
                                            // egui ctx, and (native) the emu thread
}

impl ApplicationHandler<AppEvent> for App {
    fn user_event(&mut self, _, AppEvent::EmuFrame) {
        // the emu thread finished a frame: housekeeping (perf/HUD pushes,
        // FDS flush, perf logging) then request_redraw().
    }
    fn window_event(&mut self, event_loop, _, event) {
        match event {
            WindowEvent::RedrawRequested => {
                self.upload_framebuffer();   // texture copy of the presented frame
                self.render_egui_shell();    // menu bar + status bar + (opt) debugger
                self.surface.present();
            }
            WindowEvent::KeyboardInput { event, .. } => self.handle_key(event),
            ...
        }
    }
}
```

(On wasm the produce step happens inside `RedrawRequested` itself —
`pace_and_produce_wasm` — since the only redraw hook the web backend exposes
is `request_redraw()` → `RedrawRequested` on rAF.)

## Audio architecture (the performance-pass audio engine)

<!-- Diagram source: images/frontend/audio-path.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/frontend/audio-path-dark.svg"><img src="images/frontend/audio-path-light.svg" alt="The audio path: the APU&#x27;s band-limited samples; Nes::drain_audio once per frame (with run-ahead, the shown frame&#x27;s audio); a Hermite resampler whose ratio is nudged by the queue&#x27;s fill, within 1%; a lock-free SPSC ring; the cpal callback with its start gate and resync"></picture>

- cpal opens an output stream at the configured `[audio] sample_rate` when
  the device supports it (falling back to the device default).
- The audio callback runs on cpal's audio thread and is **allocation-free**
  (closure-owned reusable mono scratch).
- A hand-rolled **lock-free SPSC ring** (`audio.rs::SampleQueue` —
  power-of-two capacity, atomic f32-bit slots, acquire/release head/tail)
  sits between the run-loop thread (producer) and the audio thread
  (consumer). No external dep; single-producer/single-consumer by
  convention.
- The run loop drains the APU after each frame and pushes through
  [`AudioOutput::push_samples`]: a 4-tap Hermite (Catmull-Rom) resampler
  (`resampler.rs`) whose ratio is nudged up to ±1% by queue occupancy —
  **dynamic rate control** (Near's law: `ratio = (1-δ) + 2·fill·δ`,
  δ = 0.01, equilibrium at the `[audio] latency_ms` target, default
  60 ms). `[audio] drc = false` bypasses to a bit-exact push. **v1.5.0 "Lens"
  Workstream H4** widened δ from the ±0.5% Near/RetroArch default to ±1% (~17
  cents — far below audibility) so the servo can drain a catch-up-burst over-fill
  in ~5 s instead of ~10 s (a real high-refresh capture showed the queue
  oscillating 68–91 ms around the 60 ms target instead of tracking it); on a
  high-refresh panel (> 75 Hz) the latency target also gets a one-time +20 ms
  bump for ring headroom against the larger bursts. The resampler stage changes
  audio *timing* only — the core's emitted samples (the determinism + audio
  oracle contract) are untouched.
- **Start-gating + hard resync**: the callback plays silence (without
  consuming) until the queue holds the latency target, then starts; a true
  underrun re-gates until refilled (one clean gap, not a crackle spiral).
  If occupancy overshoots the target by >50 ms after a produce stall, the
  producer skips batches until it returns (counted as overrun-dropped).
- **The target is at least two device callbacks (v2.7.3, frontend audit
  DESK-05).** A buffer held below one callback cannot serve it. The queue records
  the largest callback the device makes; the start-gate opens on no less than
  two of them, and the DRC servos and resyncs against `max(latency target, 2 x
  largest callback)`. Measured in a rate-matched simulation: a 20 ms target on
  a device with a 2048-frame period underran 4 times in 5 s before the change,
  0 after. The audit's own example, a 1024-frame period, did not underrun either
  way. The Performance panel's latency readout reports the raised target. The
  ring is at least 16,384 samples, so a raised target keeps its resync band.
- **A dead output stream is reopened (v2.7.3, frontend audit DESK-04).** When
  cpal reports that the stream has ended (`DeviceNotAvailable`,
  `HostUnavailable` or `StreamInvalidated`, not an xrun or an automatic
  reroute), the output is flagged. Once per produced frame the host rebuilds the
  stream over the **same** queue, at most every 2 s: on the device that was
  asked for, or the default if it is gone. The rate is the original one (the
  producer and EQ were built at it); the channel count and format are whatever
  that device plays at that rate (`reopen_layout`, preferring the original), and
  a device that cannot play the rate is retried until one can. Every stream
  build waits at most 2 s on the backend (`STREAM_BUILD_TIMEOUT`), where the
  backend honours a timeout. Keeping the queue means the emulation thread's
  producer is never re-wired. Before this, audio stayed silent until restart.
  Not under automated test (it needs a real device); the fatal-kind choice, the
  retry pacing and the layout choice are. A failure that repeats the previous one
  is not logged again.
- Underrun / overrun counters + occupancy are exposed in the debugger
  Performance panel (Phase 0).

**Presented-cadence measurement (v1.3.0 Workstream B1).** The "presented"
interval is timestamped at the `RedrawRequested` (display-refresh) signal — the
instant the compositor asks for a frame — and **not** after `surface.present()`
returns. Timestamping after present folded GPU-submit + vsync-gate +
coalesced-`RedrawRequested` jitter into the series, which made the panel's
"presented" graph bottom out and rush to catch up even while "produced"
(emulation) stayed flat. Measured at the refresh signal, present-to-present
deltas reflect the display's true visible cadence; a small, steady offset from
"produced" is the NTSC 60.0988 Hz emulation rate beating against the display
refresh, not stutter. (The timestamp is still recorded only on an actual present,
so a skipped / early-returned redraw is not counted.) A true scan-out timestamp
(a GPU present-timing query) is a possible future refinement — see
`docs/performance.md`.

The panel also surfaces two **present/produce "beat" counters** (`presented_dups`
/ `produced_dropped`, also logged to the perf CSV): a present with no new produced
frame is a duplicate (the display repeated a frame); >1 produce between presents
means the extra frames were dropped (unshown). Under wall-clock pacing both tick
roughly once every ~10 s for the 60.0988-vs-60.000 Hz beat.

Under display-sync the two counters part company, and only one of them is still
a fault signal:

| counter | divisor N = 1 | divisor N > 1 |
| --- | --- | --- |
| `presented_dups` | ~0 | **large and CORRECT** — ~(N−1) per produced frame |
| `produced_dropped` | ~0 | ~0 — still the drop diagnostic |

At N = 2 the regime *intends* each produced frame to be shown across two
refreshes, so every second present is a duplicate by design: a 45 s capture
records 1,435-2,342 of them (`docs/performance.md` v2.3.3 F2) and nothing is
wrong. Reading that number as stutter is a mistake the table above exists to
prevent. `produced_dropped` keeps its meaning at every divisor — it is the one
to watch. They are read-only diagnostics — the deeper pacer mitigation that would
*reduce* the beat (a present-aligned-to-production cadence under Mailbox) stays
deferred: it needs on-device validation across real refresh rates and carries
pacing-regression risk, so it was explicitly **dropped under the v1.5.0 "Lens"
Workstream H measure-first rule** (no headless validation path). H1's lock-free
framebuffer handoff already removes the present-blocking that amplified the beat;
these counters remain the signal for whether the cadence work is later warranted.

The Performance panel also has a **Logging** checkbox (session-only,
default OFF, native-only): while set, the app appends one CSV row per
second of everything the panel shows (produced / presented / produce-cost
interval stats, pacer anomaly counters, audio health, GPU pass time, the
active pacing regime + present mode) to
`perf-logs/perf-<rom>-<utc>.csv` under the working directory, with the
game identity (label + SHA-256) and the full run configuration (pacing
mode, present mode, audio latency/DRC, run-ahead, rewind, monitor
refresh, build) as `#`-commented header lines. Loading a different ROM
while logging rotates to a fresh file. `perf-logs/` is gitignored — the
files are offline performance-analysis artifacts (`perf_log.rs`).

**v1.5.0 "Lens" Workstream H8 — CSV ↔ panel parity.** The exporter had drifted
behind the panel; it is now built from a single ordered `columns()` list shared
by the header and every data row, and a `csv_columns_cover_panel_metrics` test
asserts every panel-surfaced `PerfView` metric has a column so the two can't
silently drift again. The row now logs the formerly-missing
`present_mode_fell_back` / `target_ms`, the audio DRC servo ratio + latency
setpoint, the run-ahead depth/throttle + rewind enabled/buffered state, and a
real `gpu_ms` (Workstream H5 put the `gpu-timing` feature in the default native
set; it requests `TIMESTAMP_QUERY` only when the adapter offers it, so the
presented image is byte-identical with it on/off and the wasm builds are
unchanged). **Workstream H7** adds a scripted capture gate:
`scripts/perf/perf_capture.sh` drives a bounded windowed run with logging
auto-enabled via the `RUSTYNES_PERF_LOG` env hook, then
`scripts/perf/perf_log_check.py` asserts `underruns` / `produced_max` /
`catchup_bursts` / `snap_forwards` stay within bounds (a maintainer-local /
on-display gate — pacing + audio behavior needs a real display + audio device,
so it skips cleanly when headless).

Sample rate matching: the APU is configured at startup with the stream's
actual sample rate and emits directly at that rate via blip_buf-style
band-limited synthesis. The Hermite stage only absorbs the residual
host-clock vs DAC-clock drift — the core's emitted samples are part of the
determinism contract and never depend on wall-clock feedback.

### Audio settings (Settings → Audio)

The Audio tab exposes the output-mix controls, all of which default to a
byte-identical no-op so the shipped sound is unchanged until the user touches
them:

- **Master volume / Mute** (`[audio] volume` / `muted`) — a single gain applied
  at the cpal consume point (lock-free, post-resampler). Default `1.0` / un-muted.
- **Per-channel mute** (`[audio] channel_mask`) — six checkboxes (pulse 1 / pulse
  2 / triangle / noise / DMC / Mapper Audio). A cleared bit forces that channel's
  contribution to `0` before the non-linear mixer. Default `0x3F` (all on).
- **Per-channel volume** (`[audio] channel_gain`, v1.4.0 Workstream C) — a slider
  (`0.0`–`2.0`) per channel, generalizing the mute mask (`0.0` = muted, `1.0` =
  full). The five internal APU channels are always shown; the **expansion-audio**
  channel (index 5) appears only when the loaded mapper has on-cart audio, labelled
  with the chip — discovered dynamically via `Nes::expansion_audio_chip()` (which
  consults the cached `MapperCaps::audio` flag + mapper id: VRC6, VRC7 (OPLL),
  MMC5, Namco 163, Sunsoft 5B, FDS). The gains are pushed into the core under the
  emu lock (`Nes::set_apu_channel_gain`) and re-pushed on each ROM load / power
  cycle (a fresh `Nes` boots at unity). In the core APU mixer the gain scales each
  channel's raw integer output and rounds back to an integer before the non-linear
  lookup mixer (so it is a clean generalization of the integer mute gate); a "Reset
  volumes (1.0)" button restores unity. Default (all `1.0`) takes the exact
  pre-gain mixer path — byte-identical, so the determinism contract + the audio
  oracle are unaffected. (Per-channel gain must touch the core because the
  non-linear mixer combines the channels before output — there is no per-channel
  split downstream — but the unity fast-path guarantees the default is provably
  unchanged.)
- **Graphic EQ** (`[audio] eq_enabled` / `eq_bands` / `eq_20_band` / `eq_bands_20`)
  — a default-off frontend output stage owned by the producer (`audio.rs::EqStage`),
  bypassed (zero overhead) when off / flat. The classic five-band voicing
  (60 / 240 / 1k / 3.8k / 12k Hz, ±12 dB) is the default; **v1.7.0 "Forge"
  Workstream H3** adds a **20-band graphic EQ** at the ISO third-octave centers
  (25 Hz–20 kHz, `eq.rs::EQ20_FREQS`), selected by the "20-band graphic EQ"
  checkbox (`eq_20_band`). The `Equalizer` is band-count-generic (a `Vec<Biquad>`
  cascade); a flat bank in either mode is a true bypass and bit-identical to a
  no-EQ build. A pre-v1.7.0 config (no `eq_20_band` / `eq_bands_20` keys) loads
  with the 5-band voicing and a flat 20-band default — byte-identical.

The following four groups are all **v1.7.0 "Forge" Workstream H3** additions —
each a frontend, output-only stage applied after the core has handed off its
mono samples, all bypass-by-default so the shipped sound is byte-identical
(see `docs/adr/0020`):

- **Stereo image** (`[audio] pan` / `reverb_mix` / `reverb_room` / `crossfeed`) —
  the NES APU is mono and the deterministic core hands the frontend one mono
  master, so this widens that master to stereo in the cpal callback
  (`audio_dsp.rs::StereoStage`). A per-APU-channel **pan** array (`-1`=L … `+1`=R,
  default all `0.0`=center) collapses to the *average* master pan applied to the
  mono master (true per-channel panning needs the core split deferred to v2.0); a
  small Schroeder **reverb** (4-comb + 2-allpass, `reverb_mix` wet, `reverb_room`
  decay, default `0.0`=dry); and a headphone **crossfeed** (default `0.0`=off). At
  center pan / 0 reverb / 0 crossfeed (the default) `StereoStage::is_bypass()` is
  true and the callback emits the mono value duplicated to L/R **bit-for-bit** —
  the byte-identical pre-H3 output. The reverb is rebuilt on the audio thread only
  when a param generation changes (the params are pushed lock-free from the UI).
- **Per-context volume** (`[audio] master_volume` / `volume_game`)
  — master × game legs folded into the single cpal consume
  gain alongside `volume` / `muted` (`AudioConfig::effective_gain_for`). (Until v3.8.2 there
  was a `volume_menu` too, for while no game is loaded, when nothing sounds. A settings file
  that has it still loads; it is left out when the file is next written.) Both
  default to `1.0`, so the product equals the existing `effective_gain()` exactly
  until a slider moves — byte-identical default.
- **Output device picker** (`[audio] output_device`) — a combo box listing the
  enumerated cpal output devices plus "System default" (`None`). A named device is
  opened at the next stream open (restart); an absent / now-unplugged device falls
  back to the host default gracefully (`AudioOutput::try_new`'s `device_name`).
  Native-only (cpal enumeration); the wasm path is unaffected. Default `None` =
  the system default device (today's behaviour).

### Audio Mixer panel (Tools → Audio Mixer, v2.1.6 "Expansion Audio")

A dedicated tool panel (`debugger::audio_mixer`, `ToolPanel::AudioMixer`) that
unifies the per-source **mix balance** with **per-channel visualization** in one
window, for *any* ROM — cartridge audio, not just `.nsf` tunes. It renders in
`DebuggerOverlay::tool_panels` (which owns both the persisted `Config` and the
optional `&mut Nes`), so it works whether or not the deep debugger overlay is
open, and remains usable with no ROM loaded (the scopes sit flat).

- **Mix balance** — a slider (`0.0`–`2.0`) + mute checkbox per source: the five
  base 2A03 channels (pulse 1/2, triangle, noise, DMC) and the on-cart
  **expansion** channel (index 5), which is enabled + labelled with the detected
  chip family (`Nes::expansion_audio_chip()`: VRC6 / VRC7 (OPLL) / MMC5 / Namco
  163 / Sunsoft 5B / FDS) and greyed out on boards with no expansion audio. These
  edit the **same** `[audio] channel_gain` / `channel_mask` config the Settings →
  Audio tab does — the two surfaces stay in sync — and are the existing
  determinism-safe core UI overlay (`Nes::set_apu_channel_gain` /
  `set_apu_channel_mask`). **The mix is a frontend re-weight, not a synthesis
  change**: at the unity default the core mix takes the exact integer-gate path
  and is byte-identical, and because the gains/mask are never serialized into the
  `.rns` save state or `.rnm` movie, a save-state / TAS / netplay replay is
  byte-identical **regardless of the slider positions** — the recorded sound is
  always the core's own output.
- **Presets** — `Authentic (HVC-001)` (unity — the byte-identical default),
  `Balanced` (a Mesen-style "rebalanced VRC6 vs HVC-001" bias that tames a hot
  expansion chip and nudges the DMC down), and `Expansion boost` (pushes the
  expansion channel forward), plus a `Reset to unity`. Each writes a `[f32; 6]`
  into `channel_gain` and is clamped to the slider range.
- **Per-channel visualization** — a master scope plus per-channel rolling
  oscilloscope traces and peak **VU meters** for the six sources, sampled once per
  redraw from the read-only `Nes::apu_snapshot` DAC taps. This includes the v2.1.6
  `ApuDebugView::external` **expansion tap** (`Apu::external_out()`), a
  write-only-from-synthesis / read-only-to-observers copy of the raw external
  contribution that is never read back into the mix and never serialized — so the
  scope is display-only and determinism-neutral. The scope-ring / trace / VU
  primitives live in the shared `debugger::audio_scope` module, reused verbatim by
  the NSF player panel (which now also plots the expansion chip's own scope + VU).

Edits are applied to the core immediately (after the egui pass, no emu lock held
inside the closure) and persisted to `config.audio` on change, exactly like the
other audio preferences.

### HD-pack conditions and the frame shown (v3.8.2)

The memory a pack's `<condition>`s watch is captured when a frame is produced,
together with its tiles (`EmuCore::capture_hd`), not when it is drawn. With run-ahead
the console has gone back to an earlier frame by then, and a condition on a flag that
changes every frame chose the replacement for the wrong one.

The picture is composed once for a frame, whatever the display's rate, and not again
while nothing it depends on changes (`HdShown`). A `frameRange` condition counts the
game's frames; before v3.8.2 it counted redraws.

### HD-pack images and archives (v3.8.3)

Every image is decoded to eight-bit RGBA, whatever its depth, and must have the size
its header says. An archive's claims reserve 4 MiB at the most, and an entry past
64 MiB is refused, not cut. The HD-Pack Builder writes 32,768 tiles to a sheet, the
tallest image the loader takes, and further sheets after it (`tiles1.png`, ...).

### HD-pack HD audio (v1.6.0 "Studio" Workstream H, `hd-pack`)

A pack belongs to its game, picture and music together (v3.8.2,
`App::drop_hd_pack`): closing the game, opening another, unloading the pack and a
pack that fails to load each take both away. The saved mapping from ROM to pack is
only removed by **Unload**. The compositor runs only on a whole frame of tile
sources (`App::composite_hd_frame`).

An HD-pack can ship external, studio-quality OGG Vorbis tracks that replace /
layer over the game's audio — the biggest Mesen2 gap vs ADR 0014. The
`hires.txt` declares them with `<bgm>album,track,filename` (looping background
music) and `<sfx>album,track,filename` (one-shot sound effects); the game
*selects* a track at run time by writing to the HD-pack audio-control register
at **`$4100`**. `src/hd_audio.rs` parses the declarations, decodes the OGG files
to mono PCM (resampled to the device rate, via the pure-Rust `lewton` decoder
pulled in only by the `hd-pack` feature), and runs an `HdAudioMixer`.

This is an **output-only** tap, the audio analogue of the HD tile-substitution
on the framebuffer and Workstream G's A/V-recording tap: it sits in the
**frontend** audio path, on top of the buffer the core already produced
(`Nes::drain_audio_into`). Each produced frame `EmuCore::produce_one_frame`
*peeks* `$4100` (a side-effect-free read of the already-produced bus state, like
the HD-pack `<condition>` watched-memory snapshot) and, if the control byte
selected a track, sums the decoded PCM into the drained APU buffer **in place**
before it reaches the DRC resampler / cpal queue (the same insertion point the
A/V recorder taps). It mutates no emulation state and adds no determinism
surface — the core's deterministic per-frame audio (save-state round-trip / TAS
replay / netplay) is untouched. The mixer is `Option`-gated on `EmuCore`; with
no audio pack loaded — or the `hd-pack` feature off — the audio is byte-identical
to the stock build. The `$4100` selection is **best-effort**: RustyNES does not
intercept the register write (no core change), so the frontend reads the value
back and treats a *change* as the trigger edge — packs whose cart maps `$4100`
into readable expansion space drive it faithfully; on pure open-bus carts the
selection is inert (since v3.8.4, `Nes::cpu_bus_peek_driven`: until then the bus's last byte
was taken for all seven registers) (a documented honesty caveat, like the BestEffort mapper
tier). Folder packs are supported; `.zip`-pack audio is a future extension.
Audible playback is a **maintainer manual-check** item (no audio device in CI);
the parse, the `$4100` trigger-edge logic, and the mixer buffering are
unit-tested.

### Browser audio (AudioWorklet)

The wasm builds (`wasm_audio.rs`) output through an **AudioWorklet** whose
`process()` callback runs on the browser's dedicated audio rendering
thread — decoupling audio from the single wasm main thread exactly as the
native lock-free ring + cpal callback decouples it on desktop (it replaces
the deprecated `ScriptProcessorNode`, which kept its callback on the main
thread and contended with the emulator + rAF loop). The worklet processor
is a small JS module embedded as a string and loaded via a `Blob:` URL (no
separate asset to ship, no GitHub-Pages `--public-url` path concern).
GitHub Pages can't set the COOP/COEP headers `SharedArrayBuffer` needs, so
the main thread `postMessage`s each frame's samples to the worklet and the
worklet `postMessage`s its ring occupancy back — and that occupancy drives
the **same Hermite DRC law as native** (`resampler.rs` is target-agnostic),
holding the worklet ring at an 80 ms target. `ScriptProcessorNode` remains
an automatic fallback when the browser lacks `AudioWorklet`. The worklet
ring health (occupancy / underruns / overruns) is surfaced in the wasm
Performance panel.

Loading a game empties the worklet's ring with a message (`clear_ring`, v3.8.2). Before,
only the fallback's ring was emptied, so up to half a second of the last game's sound
played into the next. The worklet also counts the samples it drops when its ring is full,
which the Performance panel shows with the main thread's; they went uncounted. The
worklet is `src/wasm_audio_worklet.js`, and `services/hosted/test/audio-worklet.test.ts`
runs it without a browser.

### Browser pacing (rAF display-sync)

On wasm the frame loop is driven by `requestAnimationFrame` (winit's web
backend delivers `RedrawRequested` on rAF). When the measured rAF cadence
matches the console rate within 3% (a ~60 Hz panel showing 60.0988 Hz
content), the pacer engages **display-sync**: exactly one emulated frame
per rAF, with the audio DRC absorbing the sub-percent rate difference —
eliminating the wall-clock-vs-rAF beat that otherwise dups/drops a frame
every ~9 s. On 120/144 Hz panels (cadence far from the console rate) it
keeps the wall-clock-delta catch-up, which is correct there. The Perf
panel's pacing field reads `raf-display` or `raf` accordingly.

<a id="web--wasm-parity-v170-forge-workstream-h6"></a>

### Web / wasm parity (v1.7.0 "Forge" Workstream H6)

Five additive, web-only browser-platform features bring the wasm build closer
to native parity. All are wasm-only (`#[cfg(target_arch = "wasm32")]`) or behind
the existing off-by-default `script-wasm` feature, so the native build is
byte-identical and the deterministic core is untouched (AccuracyCoin read
139/141 then, with the two newest upstream PPU tests known gaps; 147/147 since
v3.6.2).

- **Lua in the browser.** The unified winit path runs the experimental piccolo
  Lua engine (`script-wasm` feature, ADR 0012) end-to-end: a `.lua` file picker
  / paste box in `web/index.html` hands source to the `rustynes_load_script` /
  `rustynes_stop_script` bridge (`wasm_script.rs`), the `App` drains it
  (`take_pending` → `load_script_wasm` → `pump_scripts_wasm`) once per produced
  frame under the live `Nes`, and overlay draws render through the egui pass.
  Writes (`emu.write`) are gated during browser netplay, mirroring the native
  cheat-path policy. piccolo is observational/overlay-only and explicitly NOT
  byte-parity with native mlua (ADR 0012); it is never part of the determinism
  oracle. With the feature off (the shipped default) the bridge is absent and
  the JS controls no-op.
- **File System Access API** (`wasm_io::save_file_with_fallback`, ADR 0021).
  TAS `.rnm` exports save through a real `showSaveFilePicker` "Save As" dialog
  where the browser supports it (Chromium-family), with a graceful fallback to
  the synthetic-anchor download (`download_bytes`) on Firefox/Safari. The API is
  reached dynamically via `js_sys::Reflect`, so no `web_sys_unstable_apis` flag
  is needed; save-states stay on IndexedDB (`wasm_idb.rs`).
- **Gamepad API** (`wasm_gamepad.rs`). The page polls
  `navigator.getGamepads()` on every `requestAnimationFrame`, folds the
  browser "standard" (Xbox) mapping + the left analog stick into a `Buttons`
  mask (South=A, West/East=B, Back=Select, Start, D-pad), and pushes it through
  the `rustynes_gamepad_set_buttons` bridge. The Rust side reads it at the SAME
  late-latch as touch/keyboard (`App::frame_inputs` for winit, the per-frame
  `set_buttons` in the canvas rAF loop), routed to player 1 — so it is
  recorded/replayed identically by TAS movies + netplay and adds no new
  determinism surface (empty when no pad is connected = byte-identical default).
- **PWA / offline.** A `manifest.webmanifest` + a service worker (`sw.js`,
  registered from `index.html`) make the demo installable and offline-capable.
  Since v3.8.0 the page comes from the network, asked each time (`no-cache`:
  GitHub Pages lets a browser keep it ten minutes), so the first visit after a
  deploy runs what was deployed. After 3 s, offline, or on a server error the last
  complete version is used. The `.js` and `.wasm`, which Trunk names after their
  content, are cache-first. A version replaces the one before only when all its
  files are cached. Files of replaced versions go at the start of a later visit.
  Everything whose name stays the same (icons, manifest, handbook, API pages) is
  left to the browser. Up to v3.7.6 the page was cache-first too, and that worker
  still answers the first visit after it is replaced. ROMs are loaded from local
  disk and never fetched, so nothing proprietary is ever cached. A file that is not
  of the type its name says (a Wi-Fi network's sign-in page in place of the wasm) is
  not cached either, and since v3.8.2 neither is any answer but a plain 200 (an
  empty 204 would have stayed under the file's name for good). A host that sends the
  bare address on to `index.html` has offline play too, since v3.8.2. The manifest + icons + `sw.js` are
  copied into `dist/` by the Trunk asset pipeline; the bundle stays well within
  the 5 MiB gzip size budget.
- **`?settings=` share-links** (`wasm_share.rs`, ADR 0022). A curated subset of
  `Config` (NTSC/CRT filter + knobs, overscan, theme, 8:7, zoom, FPS, volume)
  serializes to a compact URL-safe base64 blob. On load,
  `config_from_url_or_default` applies any `?settings=` over the default config;
  the "Copy share link" button mints a URL (via the `rustynes_share_link`
  bridge) reflecting the live settings and copies it to the clipboard. `decode`
  is length-capped (8 KiB) and tolerant of malformed input (silently keeps
  defaults), and the blob is version-tolerant (`#[serde(default)]` fields).

### Drag-and-drop in the browser (v3.5.0, `FE-05`)

Both browser builds accept a file dropped anywhere on the page. winit's web
backend delivers no `WindowEvent::DroppedFile`, so each build registers DOM
`dragover` / `drop` listeners on the document itself
(`wasm_winit::install_drop_loader`, `wasm::install_drop_loader`); both cancel
the default, or the browser would open the file instead. The first dropped file
is routed by `drop_route::classify` (the rule is a pure function, unit-tested on
native, and the desktop's `DroppedFile` handler reads its ROM list from the same
`is_rom_name`):

| dropped file | wasm-winit | wasm-canvas |
|---|---|---|
| `.nes` / `.fds` / `.unf` / `.unif` / `.zip` | `AppEvent::RomLoaded`, as the picker | `load_rom_bytes`, as the picker (no FDS: its parse fails and is logged) |
| `.rnm` | `AppEvent::MovieLoaded`, as F7's picker | `start_movie_from_bytes`, as F7's picker |
| `.rom` / `.bin` of exactly 8 KiB | `AppEvent::FdsBiosLoaded`, as the BIOS upload | refused (the embed has no FDS) |
| anything else | refused, logged to the console by name | the same |

The list is narrower than the desktop's File → Open on purpose: the browser load
path plays no `.nsf`. **Archives (v3.6.0):** both browser load paths unpack a
`.zip` before anything else (`rom_archive::unpack_for_web`), whether it came
from the picker, whose `accept` list now offers `.zip` (and `.unf` / `.unif`,
which a drop already took), or from a drop. The bytes arrive without a name,
so an archive is recognised by its `PK` signature; its first `.nes` / `.fds`
/ `.unf` / `.unif` entry loads, an entry over 64 MiB is refused, and an
archive with nothing loadable is reported (status bar; console in the canvas
embed) with the running game left alone. Until v3.6.0 the `zip` crate was
native-only and a zipped dump reached `Nes::from_rom` as an archive and failed
to parse. The desktop drop takes `.zip` too now (it loads through File →
Open's path, which always unpacked one). A drop is a user gesture, so a
dropped ROM starts Web Audio exactly as the picker's `change` handler does.
No unit test can run the DOM events. On 2026-10-20 the wasm-winit debug build
(`trunk build`) was driven in headless Chromium over the DevTools protocol,
dispatching synthetic `dragover` / `drop` events whose `DataTransfer` held a
real `File`: `notes.txt` logged "dropped file ignored", an 8 KiB `disksys.rom`
reached the app ("FDS BIOS accepted (8192 bytes)"), a 24,592-byte NROM was read
and delivered with Web Audio armed, and both events reported
`defaultPrevented`. **Still manual:** a real mouse drag in a desktop browser,
the `.rnm` route, and the canvas embed.

### Web battery saves and Vs. `DualSystem` (v2.9.7 "Tandem")

The wasm-winit build persists battery saves to `IndexedDB` (see
[Battery saves in the browser](#battery-saves-in-the-browser-indexeddb-wasm-winit-v297))
and runs Vs. `DualSystem` cabinets with both screens (see the "Web
`DualSystem`" paragraph under Rendering). The `wasm-canvas` embed has no
battery store; it runs cabinets since v3.5.0 (below).

**`DualSystem` in the `wasm-canvas` embed (v3.5.0, `FE-10`).** Until v3.5.0
the embed ran a cabinet's main console alone and warned that it would not get
past the attract screen. It now builds the cabinet by the same rule as the
other frontends (`app::is_dual_system`). The DOM-free half is
`canvas_dual.rs`, compiled for the embed and for the native tests:
`build_cabinet` (both consoles get the game database's mirroring correction
and the Vs. database's palette and DIP preset, as the embed's single path
gives a Vs. game), `CabinetFrame::step` (P1 from the keyboard and Gamepad API
on the main console's port 0, the touch overlay added to its chosen port so
P3 / P4 reach the sub; the coin countdown; `VsDualSystem::run_frame`; the two
screens side by side through the desktop's `gfx::compose_dual_into`), and
`drain_audio` (the main console's samples played, the sub's drained and
dropped, as on the desktop). `wasm.rs` sizes the canvas 512x240 with an
inline `aspect-ratio: 1024 / 480` (the page's stylesheet fixes 512:480, which
would stretch the pair to twice its height) and restores 256x240 and the
page's rule for a single console. F1 / F4 save and load the cabinet's own
"RVSD" snapshot under the ROM hash. F6-F8 and a dropped `.rnm` are refused
with a console note (TAS is scoped out of dual mode, ADR 0032); there is no
rewind, run-ahead or netplay, which the embed lacks for one console too.

`F10` inserts a coin, the desktop's default Insert Coin key, into the
cabinet's main acceptor or a single Vs. console's (before v3.5.0 the embed had
no coin key at all, so no Vs. game could be started in it). The countdown is
the desktop's: `VS_COIN_HOLD_FRAMES` = 3, and the latch is cleared at the top
of the frame on which it reaches 0, so the coin reads on `$4016` through two
emulated frames (`a_coin_reads_for_two_frames_then_is_released`; the
desktop's comment calls this a three-frame hold).

Verified: five `canvas_dual` tests (cabinet decision, frame-for-frame
equality with a hand-driven cabinet and pixel-exact composition, port
routing, the coin bit on `$4016`, the audio drain) and, on 2026-10-20, the
embed's debug build in headless Chromium over the DevTools protocol: a
dropped synthetic NROM ran at 256x240 with no inline style; the synthetic
flashing cabinet (`runahead::tests::flashing_cabinet`) switched the canvas to
512x240 with the inline aspect ratio, and three samples of the two halves
showed different, changing colours (`218,109,0` / `255,182,0`, then
`182,182,182` / `255,255,255`, then `0,109,218` / `109,182,255`); F7 logged
the refusal; a second NROM restored 256x240 and removed the style. **Still
manual:** a real `DualSystem` title (Tennis, Mahjong, Wrecking Crew, Balloon
Fight) coined and played in a desktop browser, and the canvas layout at
narrow widths.

### wasm size & startup + software blitter (v2.1.8 "Performance", A2 + A4)

**A4 — release wasm size/startup.** The `<link data-trunk rel="rust">` in
`web/index.html` now carries `data-wasm-opt="4"`, so the release build runs
`wasm-opt -O4` (Binaryen's aggressive speed pipeline) on the artifact instead of
trunk's default `-Oz`; `data-wasm-opt-params="--enable-simd --enable-bulk-memory"`
keeps the SIMD + bulk-memory features enabled through the opt pass (matching the
`+simd128` blitter path). Dev builds skip wasm-opt entirely, so `trunk serve`
stays fast. Startup uses **streaming instantiation**: trunk's generated loader
calls `WebAssembly.instantiateStreaming` (compile-while-download) whenever the
server sends `Content-Type: application/wasm` — GitHub Pages does, and the
service worker (`sw.js`) serves cached `Response`s with that header preserved, so
a warm PWA cache still instantiates by streaming. The bundle stays within the
5 MiB gzip budget enforced by `scripts/wasm_size_budget.sh` and the CI `web` gate.

On **code-splitting**: the two heavy optional native features are already absent
from the wasm bundle by construction — `scripting` (mlua) and `hd-pack`
(`rustynes-hdpack`) live only in the `cfg(not(target_arch = "wasm32"))` dep
table, so there is nothing to split out (the browser Lua path is the separate
default-off `script-wasm`/piccolo backend). The one heavyweight in the default
`wasm-winit` bundle is the egui debugger overlay, which is intrinsic to that
build; the lightweight split already exists as the `wasm-canvas` embed feature (a
direct canvas-2D blit with no egui/debugger). True dynamic-`import()`
code-splitting of a single `wasm-bindgen` cdylib is not supported by the trunk
toolchain we pin, so the feature-flag split (`wasm-winit` vs `wasm-canvas`) is the
mechanism, not per-symbol lazy loading.

**A2 — vectorized software palette blitter (`src/gfx_blit.rs`).** A reusable,
byte-identical CPU implementation of the core's palette-index -> RGBA emit: given
the PPU's `index_framebuffer` (`&[u16]`) plus the 512-entry LUT, it reconstructs
the RGBA frame that `Ppu::framebuffer` would produce. Scalar reference +
`wide::u32x8` (desktop) + `core::arch::wasm32` `v128` (`+simd128`, scalar
fallback otherwise); a unit test asserts SIMD == scalar byte-for-byte and against
the `build_rgba_lut` oracle. It is a validated utility (used by its bench + tests
and available to any host that has the index frame), **not** on the shipped frame
path — that stays GPU-resident (see the "Rendering" section below and
`docs/performance.md` for the measured profile and the honest note that a LUT
gather is memory-bound, so SIMD lands within noise of scalar).

## Rendering

- The PPU emits a `[u8; 256*240*4]` RGBA8 sRGB framebuffer.
- Each frame, the frontend uploads it to a wgpu texture (256×240, `Rgba8UnormSrgb`).
- A full-screen triangle pass samples the texture with nearest filter, scaled
  to the window through an aspect-ratio-correct **letterbox** transform
  (`gfx.rs::letterbox`).
- Optional NTSC filter / CRT shader runs as a second pass.

**Custom palette + palette editor (v1.5.0 D1).** A user-supplied palette
re-tints the display through the PPU's colour LUT. **Settings → Video →
Palette** offers (a) an **active-palette picker** (built-in, or any entry in the
named bank), (b) the legacy **Load .pal… / Clear .pal** file path, and (c) a
**Palette editor** (collapsing): an 8×8 per-index colour picker over the 64 base
colours, **Save as** (into the named bank), **Import .pal into bank**, and
**Delete**. The named bank lives in `[graphics.palettes]` and the selection in
`[graphics] active_palette`; the resolved base palette is pushed to the core via
`App::apply_active_palette` → `Nes::set_custom_palette` (named entry wins over
the legacy `[graphics] palette_file`) and re-applied on startup + every ROM
load. A 64-entry palette is the 192-byte form (longer 512-entry files use the
first 64 colours); the standard 2C02 composite emphasis is applied to the custom
base table by `rustynes-ppu::build_rgba_lut_from_base` /
`Ppu::set_custom_palette`. The default (built-in / unselected) is byte-identical.
Native-only file I/O (the editor + bank work on wasm; file dialogs do not).

**Generated NTSC palette (v2.1.2 F1.4).** A fourth palette source — **Settings →
Video → Palette → "Generated NTSC"** (collapsing) — synthesizes the 64-entry base
from a model of the 2C02's composite-video output rather than a hand table or a
`.pal` file. A checkbox enables it (taking precedence over the named bank + legacy
`.pal`), with live sliders for **saturation / hue / contrast / brightness /
gamma** plus **Reset to defaults**. The base is produced by the in-core
`rustynes_ppu::generate_base_palette` (Bisqwit / ares YIQ integration) and pushed
through the same `App::apply_active_palette` → `Nes::set_custom_palette` +
`build_rgba_lut_from_base` emphasis path as any custom palette — so there is no
new emphasis model. It is **off by default** (`[graphics] ntsc_palette_enabled =
false`; params in `[graphics.ntsc_palette]`), so the shipped presentation keeps
the built-in palette and is byte-identical. The synthesizer routes every
transcendental through `libm`, so its output is byte-identical across all targets
and is locked by a committed golden (`palette_gen::tests::matches_committed_golden`).

**NTSC / CRT shader ladder (v2.1.2 F2.2).** Presentation filters run as GPU
post-passes over the PPU framebuffer — **display-only**: they never touch the
core, the index framebuffer, audio, or any golden vector (the `visual_regression`
corpus stays byte-identical with any filter active). Two selection surfaces
coexist:

- **Legacy single-select** (Settings → Video): the **NTSC filter** dropdown
  (`[graphics] ntsc_filter` = `off` / `composite` / `rgb` / `composite-rt`) plus a
  binary **CRT** toggle (`crt_filter` + `crt_scanline`). The `composite-rt`
  (Bisqwit) option is the only place the Bisqwit **picture knobs** (contrast /
  saturation / brightness / hue) have a UI; a `CompositeRt` pass added via the
  stack inherits those same global knobs (`stack_ntsc_knobs`).
- **Composable stack** (Settings → Shaders): add / reorder / toggle / remove any
  of the six `BuiltinPass` variants, each with its `#pragma parameter` sliders,
  plus a save/load preset bank and constrained `.slangp` / `.cgp` import.

**Precedence:** when the stack has any enabled pass it **owns** the post-process
path and the legacy `crt`/`ntsc`/`composite-rt` filters are bypassed; otherwise
the legacy single-select applies (`App::on_gfx_ready`, and the same order in
`Gfx::render_with_overlay`: stack → CRT → Bisqwit → NTSC → direct blit).

**The three composite rungs** (there is deliberately **no** separate
"separable-kernel `nes_ntsc`" rung — the LMP pass already covers that tier):

1. `Ntsc` — a cheap simplified blur (5-tap + scanline dim + coarse fringe); not a
   signal encode/decode.
2. `Lmp88959` — a real single-pass composite encode→decode (EMMIR/LMP model),
   RGBA post-pass, composes anywhere.
3. `CompositeRt` — the faithful **Bisqwit** per-dot composite; samples the
   `R16Uint` palette-**index** framebuffer, so it must be the first pass.

**Live dot-crawl (phase).** The NES steps its colour phase through 3 frame states
(`Ppu::ntsc_phase()` → 0..=2); that live phase drives emulator-synced crawl in
both composite passes — `CompositeRt` via its `videoPhase` uniform, and
`Lmp88959` (F2.2) by advancing its base subcarrier phase `video_phase / 3` turn
on top of the user's static `phase` slider. The frontend snapshots the phase
whenever a phase-consuming pass is active (`Gfx::shader_stack_needs_phase` /
`BuiltinPass::uses_phase`); the phase is decoupled from the (heavier) index-FB
snapshot so a Lmp-only stack gets crawl without the index upload.

**Palette ↔ pass interaction.** The generated/custom palette (F1.4, `.pal`, named
bank) re-tints the **RGBA** framebuffer, so it feeds the RGBA passes (`Ntsc`,
`Lmp88959`, `Crt`) — but **not** `CompositeRt`, which decodes the raw palette
**index** and is therefore independent of the RGBA palette choice.

**Marquee CRT stack (v2.1.9 "Presentation & Signal", B6).** Three additional
single-pass CRT shaders — WGSL ports of the reference libretro *slang* presets —
live in the shared `rustynes-gfx-shaders` crate as **new WGSL files**
(`crt_royale.wgsl`, `crt_guest.wgsl`, `megatron.wgsl`), enumerated by the
`CrtStackShader` registry (stable slug + display name + index-texture flag):

- **CRT-Royale** — a Gaussian scanline beam integrated over the nearest source
  rows in gamma-linear light (beam width follows luminance), a selectable
  phosphor mask (aperture grille / slot / shadow-dot), photometric in/out gamma,
  barrel curvature + edge vignette.
- **CRT Guest Advanced / guest-dr-venom** — a power-shaped (crisper) beam with
  configurable width + sharpness, a 5-tap halation glow mixed in linear light,
  the shared mask selection, and curvature.
- **Sony Megatron (HDR)** — per-subpixel phosphor lighting driven into an exposed
  HDR headroom, with an SDR Reinhard tone-map fallback (the HDR hook remains in
  the uniform for a real HDR swapchain path).

All three share a 64-byte `rect / crop / params / aux` uniform: `params` carries
scanline weight, mask strength, mask type, and curvature; `aux` carries the
per-shader beam/gamma/glow/HDR knobs. Each is gate-validated as real,
compilable WGSL by a **naga** parse+validate test (`crt::tests::crt_stack_shaders_parse_and_validate`,
the same front-end + validator wgpu runs at `create_shader_module`).

They are wired as first-class `BuiltinPass` variants
(`CrtRoyale` / `CrtGuest` / `Megatron`) selectable from **Settings → Shaders**,
each exposing its `#pragma parameter` sliders (declared in `crt.rs`, ordered to
match the uniform slots so the generic declaration-order fill in
`ShaderStack::render` places each knob correctly; the trailing "source rows" aux
slot is left 0 and each shader falls back to 240 via `select`). Five showcase
entries join the built-in preset bank (CRT-Royale, CRT-Royale Curved, CRT Guest
Advanced, Sony Megatron, Raw NTSC Signal). **Per-game shader presets**:
`PerGameConfig` gains an optional `shader_preset` name resolved on ROM load
against the user preset bank then the built-ins (`ShaderPresetBank::resolve`) and
applied to the live stack — `None` / an unknown name applies nothing, so the
default load path stays byte-identical and the core is untouched.
Since v3.8.2 it holds for that game only: a save writes the player's own stack, and
the next game gets it back, unless the player changed the stack while the game ran
(`Config::set_game_stack`).

**Raw NTSC signal-decode pass (v2.1.9 P4).** `signal_decode.wgsl` is the display
companion to the new core `rustynes-ppu::raw_signal` model. Like `CompositeRt`
it samples the palette-**index** framebuffer, but instead of Bisqwit's baked
tables it reconstructs the 2C02's **actual two-level chroma square wave** from
the index + emphasis (8 sub-samples/pixel over a 12-unit subcarrier wheel, with
per-line dot-crawl phase and emphasis attenuation — byte-for-byte the same model
as `raw_signal.rs`) and demodulates it with a windowed quadrature filter. Because
it decodes the true signal, it reproduces signal-domain artifacts an RGB
re-encode structurally cannot: composite colour bleed, dot crawl, and the
waterfall/dither transparency tricks. Off by default (a deliberate visual
choice, re-blessed like the generated palette); the default framebuffer +
`visual_regression` corpus stay byte-identical.

**Differential phase distortion (v3.1.0, `T-COMPOSITE-ARTIFACTS`, ACC-02).** The
signal-decode pass's sixth knob, `diff_phase` (degrees per palette row, default
**0 = off**), rotates the demodulated hue by that angle times the centre pixel's
palette row (0-3), in the direction of a delay. NESdev "NTSC video": the PPU's
level-dependent output impedance delays the chroma phase more at brighter
levels, "about 2.5° (2C02E) or 5° (2C02G) of additional rotation for each row of
the palette". Greys carry no chroma and are unaffected. The other composite
artifact the page describes, colour error between neighbouring pixels (8
clocks per pixel against a 12-clock colour cycle), is what this pass already
reproduces by decoding the true signal, so v3.1.0 adds only the distortion.
Presentation only: no emulated byte changes, so no epoch rise. The knob is in
Settings, Shaders on the desktop and the default `wasm-winit` web host; the
`wasm-canvas` embed has no shader stack and the mobile hosts do not run this
pass. The CPU Bisqwit filter does not model it.

**Board composite output stage (v3.7.4, `VC-1`).** The signal-decode pass's
seventh knob, `board_stage` (default **0 = off**), runs the reconstructed
composite signal through the console's video output stage before
demodulation. The stage is modelled from the schematic on the NESdev wiki's
"PPU pinout" page (the 2SA937 emitter follower, 110 ohm series resistor and
560 pF shunt into a 75 ohm TV; forum thread t=18508): a single-pole RC with a
-3 dB corner near 6.26 MHz, discretised as an 8-tap causal FIR at the 12-phase
composite rate. The model, its tests and its derivation are
`rustynes_ppu::BoardStage` (`crates/rustynes-ppu/src/composite_board.rs`); the
shader bakes the same taps, and a frontend test parses the WGSL and holds the
two equal. Because the colour burst passes through the same network, the
decoder locks to the filtered burst: the shader multiplies the demodulated
pair by `H(f_sc) / |H(f_sc)|^2`, so a flat colour decodes as before and only
the frequency-dependent part survives (softer luma edges, asymmetric chroma
transitions). The frequency response is plotted in
[`images/board-composite-response-light.svg`](images/board-composite-response-light.svg)
(and its dark twin, `-dark.svg`),
regenerated by `scripts/video/board_stage_response.py`. The uniform buffer
grew from 16 to 20 floats for the knob's `board` vec4; every other pass binds
the 16-float prefix. `shader_pass::pass_wgsl` is the only place a stack
pass's shader is chosen, and a test lays out every pass's uniform with naga
and checks it fits the shared buffer. The FIR's history taps reach up to
seven sub-samples left of the window, so near the left edge they sample
negative positions. All eight taps read the signal through a helper whose
sub-sample index is the floored position minus `col * 8`, which keeps the
subcarrier phase continuous. The main demodulation window uses the same index
(v3.7.4, `T-SIGNAL-DECODE-LEFT-EDGE`; it had a truncating `% 8`, so with the
stage off the leftmost pixels decoded eight sub-samples off in phase), so
the edge decodes like mid-line with the stage on or off. A short demodulation
window is not a whole number of subcarrier cycles, so it mixes DC and chroma into all of Y, I and Q. With
the stage on, the pass accumulates the window's 3x3 response to DC and to the
subcarrier's cosine and sine, solves for a flat field's components, applies
the burst lock to the chroma pair only, and re-applies the window. A flat grey
then decodes identically with the stage on and off. A flat colour differs only
by the square wave's harmonics, which the stage treats differently from the
fundamental: at the sharpest setting (half-width 8) by at most 0.008 rad of
hue, 3.3 % of saturation and 0.0013 of luma, and at half-width 24 by 0.001 rad
and 0.05 %. CPU mirrors of the pass in the frontend tests check all of this
over every chroma entry and line phase. Presentation only: no emulated byte changes, no
epoch rise, and with the knob at 0 the pass's arithmetic is the previous one.
The knob is in Settings, Shaders on the desktop and on the default
`wasm-winit` web host, which share the settings UI; the lightweight
`wasm-canvas` embed has no shader stack, and the mobile hosts do not run the
signal-decode pass. NES_MiSTer PR #468 (an HDL composite encoder) was never
read.

**Decoder-matrix palette presets (v3.7.4, `VC-2`).** The palette selector
(Settings, Palette) lists three presets between "Built-in" and the named
palettes: the textbook NTSC matrix, and the Sony CXA1870S's Japan and USA
demodulation axes (datasheet E95431-TE, items 60-67: R-Y at 96 or 112 degrees,
G-Y at 240 or 252 degrees, R/B 0.8 and G/B 0.3). The choice is stored as
`graphics.palette_preset` (a preset id, never written while unset) and is
exclusive with `graphics.active_palette`; the generated NTSC palette still
takes precedence over both. The decoding is `rustynes_ppu::generate_decoder_palette`
(`crates/rustynes-ppu/src/palette_decoder.rs`), written from the NESdev wiki's
"NTSC video" levels and decoding recipe; [`crt-composite.md`](crt-composite.md)
has the method. The Blackstripe `.pal` files are not bundled. The default
palette is unchanged.

**Vs. `DualSystem` two-screen presentation (v2.1.2 F2.1).** A loaded Vs.
`DualSystem` cabinet (Balloon Fight / Wrecking Crew / Tennis / Baseball) runs both
cross-wired consoles and presents them together. The core dual engine
(`VsDualSystem` / `Emu::Dual`) already existed; the frontend adds an **additive
`EmuCore::dual` field** (mutually exclusive with `nes`), a `produce_dual_frame`
step that harvests both framebuffers + plays the main console's audio, a
`latch` branch routing P1/P2 → main and P3/P4 → sub, and a composed two-screen
present: `Gfx::compose_dual_into` arranges the screens **side-by-side** (512×240,
default) or **stacked** (256×480) per `[graphics] dual_screen_layout`, blitted via
the always-on dynamic `Gfx::render_dual` with an aspect-correct letterbox. Coin
(F10) routes to the main acceptor. Detection + install happen at ROM load
(`Emu::from_rom_with_sample_rate`), with the Vs.-DB DIP + RGB palette applied to
both consoles. Every load path makes the same decision through
`App::cabinet_for_image` (FDS and NSF images excluded, then
`App::build_dual_cabinet`): the menu, drag-and-drop and Recent ROMs through
`load_rom_from_path`, a ROM given on the command line through
`finish_start_nes`, and the browser through `install_nes_wasm`. Until v2.9.8 the
command-line path installed a cabinet image as a single console, which runs the
main CPU alone and never completes the boot handshake. The single-console path is byte-identical (the dual path is a
parallel branch at each chokepoint). **Scoped out in dual mode (ADR 0032):**
netplay, TAS, the debugger, and HD-pack. **Save states work in dual mode since
v2.9.7**, through the cabinet's own "RVSD" snapshot: `EmuCore::save_state_blob`
/ `restore_state_blob` (ADR 0032's first amendment). **Rewind and run-ahead
work in dual mode since v3.1.0** (`T-PS-dual-runahead`, the second amendment),
on the whole cabinet and never on one console, because the two share a WRAM
and drive each other's `/IRQ`. The cabinet has its own rewind ring
(`VsDualSystem::enable_rewind_with`, sized from `[rewind]` by `rewind_budget`
like a single console's), whose entries are whole RVSD containers with both
framebuffers, so a step back (`VsDualSystem::rewind_step_back`) restores both
screens exactly without re-rendering. Run-ahead is
`RunAhead::run_cabinet_ahead` / `finish_cabinet`: the single-console cycle on
the cabinet, rolled back with `VsDualSystem::restore_quiet`, which keeps the
ring. `produce_dual_frame` routes `rewind_held` and the run-ahead depth to
them; the cabinet still keeps stock timing (no overclock). Real-cabinet boot stays fixture-limited (the circulating
dumps are the MAME maincpu half only).

**A cabinet is a loaded game to the shell (v3.8.3).** Whoever asks whether there is a
game asks `EmuCore::is_loaded`, and the menus and the status bar show
`EmuCore::game_facts`: the main console's, with `cabinet` set. They looked at `nes`, which
a cabinet leaves empty, so save states, coins and Reset were greyed out or did nothing,
screenshots said that no ROM was loaded, and a build without the emulation thread never ran
the cabinet. Reset presses the button of both consoles; a screenshot, to a file or the
clipboard, is both screens in the chosen layout. What works on one console only stays
off, and the F6/F7/F8 keys say so.

**Present-path parity (v2.1.10 "Web Parity").** The **libretro** core
(`crates/rustynes-libretro`) now presents Vs. `DualSystem` cabinets too: it detects
them with the same `Emu::from_rom` and composes the two 256×240 framebuffers
side-by-side into a 512×240 XRGB8888 image (MAIN left, SUB right), presented within
a 512-wide `max_width` geometry so RetroArch draws the variable width without a
geometry renegotiation. Ports 0/1 → MAIN P1/P2, 2/3 → SUB P1/P2; MAIN audio plays;
save states use `VsDualSystem::snapshot`/`restore`; memory maps expose the MAIN
console. See `docs/libretro/advanced_features.md`. Mobile remains deferred.

**Web `DualSystem` (v2.9.7 "Tandem").** The wasm-winit build now runs a cabinet
too. Its load path (`AppEvent::RomLoaded` → `start_nes` → `finish_start_nes` →
`App::install_nes_wasm`) calls the desktop's detection
(`App::build_dual_cabinet`: the NES 2.0 header or the Vs. database), installs the
cabinet with `EmuCore::set_dual`, and runs the same `produce_dual_frame` (MAIN
audio goes to the Web Audio ring) and the same two-screen present
(`Gfx::compose_dual_into` + `Gfx::render_dual`, now compiled for wasm32; the
composed texture is 512×240 or 256×480, far inside WebGL2's limits). Input is the
desktop's: P1/P2 → main, P3/P4 → sub, Insert Coin → the main acceptor. The
single-console present is unchanged: the dual branch is taken only while a
cabinet is loaded. Save states work with a cabinet loaded, through the same
`EmuCore::save_state_blob` / `restore_state_blob` as the desktop (the cabinet's
"RVSD" snapshot, stored in the ordinary slots; the slot grid shows a
placeholder thumbnail for it, like the desktop grid). The
lightweight `wasm-canvas` embed has one 256×240 canvas and no second console,
so it runs the main console only and warns in the console
(`app::warn_dual_system_main_only`). The browser run itself is a manual check
(no headless browser GPU present in CI). The "Vs. DualSystem title" console
note no longer fires from `apply_vs_db` on every such load: it said the core
could not boot the cart, which had been false on the desktop since v2.1.2. It
now fires only where no cabinet is built.

**Pixel aspect ratio.** When `[ui] pixel_aspect_correction` is on, the
letterbox targets the NES's native **8:7** PAR (display aspect
`(256 · 8/7) / 240`); off, it keeps the square-pixel 256:240 aspect. The
toggle (View menu / Settings → Video) rewrites the letterbox uniform live via
`Gfx::set_pixel_aspect`.

**Overscan crop (v1.5.0 D2).** The blit uniform's `crop` half is a per-side
crop on both axes — `crop.xy` = (V-scale, V-offset), `crop.zw` = (U-scale,
U-offset). The legacy binary **Hide overscan** toggle (`[graphics]
hide_overscan`, = top + bottom 8 px) and the per-side `[graphics] overscan`
(Top/Right/Bottom/Left, in NES pixels) are folded by `gfx::effective_overscan`
and pushed live via `Gfx::set_hide_overscan` + `Gfx::set_overscan`. **Settings →
Video → Overscan (per-side)** has live sliders + reset. The same per-side crop
is applied uniformly across the direct blit and the CRT / NTSC / Bisqwit /
shader-stack final passes. All-zero + toggle off is byte-identical.

**Lock discipline at present (`emu-thread`).** The egui shell runs every
frame and holds the emu lock inside the egui closure only while a panel that needs
the live `Nes` is open ("The one exception" above). Two render branches in
`RedrawRequested`:

- The common **hidden** branch (debugger off, no `nes`-reading tool panel
  open) refreshes `App.present_staging`, **drops the lock**, then renders the
  shell with `nes = None` and presents with the lock released (so Fifo vsync at
  present can't block the emu thread). **v1.5.0 "Lens" Workstream H1 — when the
  dedicated emu thread is producing and this present needs nothing from the live
  `Nes` beyond the RGBA framebuffer (no NTSC composite-rt index buffer, no HD
  pack), `present_staging` is refreshed from a triple-buffer handoff
  (`present_buffer.rs`) the emu thread published into, so the present path takes
  the emu mutex *not at all* for the framebuffer.** Before H1 it copied the
  240 KiB framebuffer out of `EmuCore::present_fb` under the emu lock, which
  serialized the present against the emu thread's whole `produce_one_frame`
  (~8.5 ms with run-ahead) — on a 144 Hz panel the present could block up to a
  full produce (the flat-cost / spiky-`produced_max` signature in the
  2026-06-16 perf capture). The triple buffer is guarded by a small dedicated
  mutex held only for the brief copy, never across emulation work; the published
  bytes are exactly `nes.framebuffer()`, so it is a pure presentation-path
  change (determinism unaffected). The conditional cases (NTSC composite-rt index
  buffer, HD-pack snapshots) and the synchronous / wasm single-threaded builds
  keep the prior under-lock copy.
- The **locked** branch is taken when the debugger overlay is visible OR a
  tool panel that reads `&mut Nes` is open (today: Cheats / ROM-Database) —
  `needs_nes`. It holds the lock across the egui pass so the chip panels can
  inspect the live core. When the `hd-pack` feature is active and a pack is
  loaded, this branch ALSO captures the HD snapshots (tile-source, the 8 KiB
  CHR pattern space, watched-memory) under the same lock, runs the compositor,
  and presents the upscaled buffer through `render_hd_with_overlay` — so a
  loaded pack substitutes regardless of whether the debugger/tool panels are
  open (v1.7.1 #3; previously this branch silently presented the stock
  framebuffer). The deep-overlay panels still draw on top via the `overlay`
  closure.
- **The HD telemetry runs only while something uses it (v3.8.2, S3.1).**
  `EmuCore::set_hd_capture` holds the PPU's arm flag and the CHR snapshot's
  together: on while a pack is loaded or the HD-Pack Builder records, off
  otherwise. `App::sync_hd_capture` calls it at each change, both locked branches
  call it again just before they read, and `EmuCore::set_nes` puts it on a new
  console, which the core creates with the telemetry on. Consoles that are never
  shown go through `hdpack_off::console`, and a test scans the sources for one
  that does not. The lock-free branch is skipped while the builder records too: it
  carries only the framebuffer, so with no pack loaded the builder used to
  observe no tiles at all under the emulation thread.

A snapshot of core facts the status bar / menu IA need (ROM loaded, FPS, FDS
disk-side count, Vs.-System flag, mapper + region labels, movie state) is
captured under that same brief lock *before* the egui pass and passed in as a
`ShellFrame`, so the build closure never re-locks.

Vsync / pacing (the display-sync matrix, `[graphics]
pacing_mode`, default `auto`):

| Regime | Clock master | Present mode | When |
|---|---|---|---|
| `display` | one emulated frame per **N** refreshes; the display sets the *phase*, the wall clock sets the *rate* | `Fifo` | some integer N puts `refresh / N` within 0.5% of the console rate (`auto` engages it) |
| `vrr` | wall clock at the exact console rate; the VRR display follows | `Fifo` | user-asserted G-Sync/FreeSync (best fullscreen) |
| `wallclock` | wall clock (sleep-then-spin pacer) | configured (`Mailbox` default) | no integer N fits (e.g. 144 Hz, 75 Hz) / fallback |

**v2.3.3 — the divisor, and why the wall clock still owns the rate.**
Display-sync used to mean *one emulated frame per refresh*, which required the
panel itself to be within 0.5% of the console rate; every 120/144 Hz display
therefore fell back to wall-clock by construction, and the free-running
producer beat against the compositor's frame callbacks (135-254 dropped frames
per 45 s — see `docs/performance.md` v2.3.3 F1). `refresh_probe::best_divisor`
now picks the integer N with `refresh / N` closest to the console rate, so
120 Hz locks at N = 2. 144 Hz and 75 Hz still return `None` — no integer
relationship exists — and correctly stay on wall-clock.

Rate is deliberately **not** derived from the present cadence. Producing on
every Nth refresh was implemented and rejected: it makes console speed a
function of render-loop reliability (presents measured 116-119 Hz on a 119.991
Hz panel, and the console inherited the shortfall exactly, running 1.4-3.4%
slow with audio underruns). Instead the wall-clock schedule is accumulated —
never rebased — and a refresh produces a frame only when that schedule says one
is due, with a half-**frame-period** "slightly early beats a lot late" window
(`period / 2`, the console frame period — an earlier `slack` field documented as
half a *display refresh* was cached but never read, and was deleted in the
PR #357 review rather than left contradicting the code). A missed
present therefore no longer slows the console. The schedule is owned by the
winit thread, *not* read through the emulator mutex: doing that on every
refresh was measured at 36 ms `cost` p95 with the console at 35 Hz.

The refresh figure itself comes from an ordered pair of sources, recorded per
capture in the perf-log header as `refresh_source`:

| `refresh_source` | where it comes from | when |
| --- | --- | --- |
| `declared` | winit `current_monitor()` → `refresh_rate_millihertz()` | whenever the windowing API answers — exact, always preferred |
| `presentation` | the Wayland compositor's `wp_presentation` `presented` event (`crates/rustynes-frontend/src/wayland_presentation.rs`) | when it does not |
| `none` | — | neither available; pacing stays wall-clock |

A compositor advertising no `wl_output` — which is not rare, and is the case on
the KDE Wayland session this was developed against — makes `current_monitor()`
return `None` for the whole session, not merely at startup. `wp_presentation`
is a stable protocol whose `presented` event carries the refresh period
outright, so it answers where the windowing API cannot, and it does not depend
on an output global existing. It binds against winit's own connection and
surface, polls non-blocking, and settles on one value per session.

v2.3.3 briefly measured the refresh instead, from redraw intervals under Fifo.
That was **removed**: a redraw interval measures the *application*, not the
display, and the two diverge precisely when it matters — it reported 20.032 Hz
on a 119.991 Hz panel while a heavy ROM ran at ~14 ms/frame. See
`docs/performance.md` v2.3.3 F4. The median + stability-quorum estimator was
never the flawed half and still runs, over the compositor's reports.

Display-sync has an occlusion watchdog (emulation+audio keep running when
the compositor throttles redraws) and a fallback to `wallclock` (sticky per
session, reported in the Performance panel) that triggers on **console-rate
error**, not present jitter: under display-sync every produced frame is
presented, so irregular presents cost evenness but never speed, and a
jitter threshold was measured downgrading the regime while it was winning
(Super Mario Bros: 1-15 drops under display-sync against 35-147 after the
fallback). As of v2.3.3 `vrr` shares the fallback but keeps the
*present-based* test — without it, `vrr` on a display that is not
actually variable-refresh collapsed to ~20 fps and stayed there — and the check
is gated behind a 600-present grace window so the startup transient (window
mapping, shader compilation, the ~7 s GPU clock ramp from P8 to P0) cannot
permanently downgrade a session. `[graphics] max_frame_latency` (1|2) sets the
swapchain depth. Input is latched immediately before `run_frame` in every
regime (late latch).

## Run-ahead (`[input] run_ahead`, native)

The browser build has none (`runahead::AVAILABLE`). Its game shares one thread with
the page, and one emulated frame takes about 7 of that thread's 16.6 ms, so a second
would pass the 75% at which the desktop's throttle gives run-ahead up. Until v3.8.2 the
page offered the setting all the same, and it did nothing. Now the menu has no Run-Ahead
there, the Settings page says why, and the Latency Oracle measures without recommending
a depth. A `run_ahead` value already in the browser's saved settings is kept, unused.

Removes the game's OWN internal input lag (most NES titles buffer input
≥ 1 frame): each visible frame the emulator runs one persistent frame with
the freshly latched input, saves state (`Nes::snapshot_core_into`, ~15 µs),
runs N−1 hidden + 1 visible frame, presents the visible (future) frame's
video+audio, and rolls back (`Nes::restore_quiet`). The persistent timeline
is byte-identical to a plain run (unit-proven in
`crates/rustynes-frontend/src/runahead.rs`), so save-states, rewind, movies and
RA process the real timeline. Auto-disabled during netplay + movie
record/playback, and (v3.8.2) while a breakpoint or an event breakpoint is armed: a
breakpoint can stop a frame half-way, and run-ahead took that for a finished frame
and ran hidden frames on from it, so with the default depth of 1 the stop was
overrun and never reported. The rest of a frame already split runs without run-ahead
as well, whether or not the breakpoint is still there. Budget-throttled (hysteresis on produce-cost p95) on hosts
that can't afford the extra frames. Cost: N extra `run_frame`s + ~140 µs of
state churn per visible frame (`docs/benchmarks.md` §8).

Measured per-level cost on a 10-core i9-10850K (v2.3.3, `flowing_palette`,
rewind on, against the 16.639 ms NTSC budget):

| `run_ahead` | work mean | work p99 | dropped / 45 s |
|---|---|---|---|
| 0 | 4.1-4.4 ms | — | — |
| 1 | 5.9-6.1 ms | 6.6 ms | — |
| 2 | 9.2 ms | 9.8-10.8 ms | 0-2 |
| 3 | 11.9-12.6 ms | 12.5-**17.2** ms | 0 **or 229** |

Those figures are `flowing_palette`, and per-ROM cost varies enough to matter:
**Super Mario Bros measures 13.5-13.7 ms at `run_ahead = 2`** on the same host,
against 9.2 ms for `flowing_palette` — 82% of the frame budget rather than 55%.
Pick the level against the heaviest ROM in use, not a synthetic one.

`3` is bimodal on that host: one capture was clean and the next dropped 229
frames with 16 audio underruns, the difference being whether p99 crossed the
frame budget. Note the throttle read `run_ahead_throttled = false` through
*both* — it keys on the produce-cost median (12.6 ms, comfortably inside
budget) and so cannot see a p99 excursion that is actively dropping frames.
Treat a p99 approaching the budget, not the mean, as the limit.

## Desktop UX shell (always-on egui)

![Wireframe of the desktop app, v3.8.0 release build: the window with its menu bar (File, Emulation, View, Tools, Debug, Help) and every menu's items, an empty game-picture area and the status bar fields; below, the Settings window's tabs (Video, Shaders, Audio, Input, Emulation), the TAStudio window (frame controls, the branches list with Load, Save and Diff, macros, the piano roll with columns A, B, s, S, U, D, L, R), the Ghost Race window and the Netplay window (host, join, spectate by address or relay match id)](images/frontend/desktop-layout.png)

*Wireframe drawn as SVG by the agy CLI from a fact sheet of every label as the
code has it (`images/frontend/src/`); the game area is an empty placeholder.*

The production desktop experience is an **always-on egui shell** that frames
the NES image independently of the (separately toggled) debugger overlay.
egui runs every frame — earlier engine lines only ran egui when the debugger
was visible.

A single `DebuggerOverlay::render_shell` (`debugger/mod.rs`) runs one
`ctx.run` per frame that, in order:

1. applies the configured theme (only on change — `ui_shell::apply_theme`);
2. builds the shell UI — menu bar + status bar + tabbed settings window +
   welcome / about / shortcuts windows + the paused overlay — via
   `ui_shell.rs`;
3. draws the wasm-netplay lobby (`extra_ui`, a no-op on native);
4. renders the tool panels (Cheats / Settings / Netplay / Cheevos / Perf /
   Input / Input Display) whenever their `show_*` flag is set, and the chip
   panels **only** when the overlay is visible (v1.7.0 beta.5 #55 removed the
   debugger toolbar HUD that used to render alongside them).

**The `MenuAction` / dispatch idiom.** The shell never mutates `App` from
inside the egui closure (the closure already mutably borrows `config`, and
re-locking the emu there would deadlock). A menu/window interaction that
needs `&mut App` is returned as a `MenuAction` in the `ShellOutput`, which
`App::dispatch_menu_action` acts on **after** the egui pass. Read-only
toggles that the menu mirrors but does not own (Fullscreen, Show Menu Bar,
Show Debugger) use a "read-only mirror" pattern — the menu shows the current
state and emits the toggle action; the app flips the real flag.

### `ui_shell` module

`ui_shell.rs` owns the shell types:

- `UiShell` — menu/window visibility, the active `SettingsTab`, the transient
  status toast, and mirrors of the pause / fullscreen / active-save-slot
  flags.
- `MenuAction` — the deferred-action enum (Open ROM, Load/Save slot, Pause,
  Reset, Power Cycle, Toggle Debugger/Fullscreen/Menu Bar, Cycle Disk Side,
  Screenshot, Insert Coin, movie record/play/branch, `OpenPanel(ToolPanel)`,
  `OpenChipPanel(ChipPanel)`, ...).
- `ShellFrame` — the per-frame read-only context captured under the brief
  lock (see Rendering).
- `SettingsTab` (Video / Shaders / Audio / Input / Emulation; v1.3.0 split the
  shader stack into its own tab and renamed "Advanced" → "Emulation"),
  `StatusMessage` (a colored, auto-fading status-bar toast), and `apply_theme`.

Per-tab content the panel sections render (`debugger/settings_panel.rs`,
`tab_section`). A setting that a build cannot apply is left out there, not shown:

- **Video** — present/pacing (desktop), NTSC/CRT, the **Palette** editor (D1), the
  per-side **Overscan** group (D2), and the A/V recorder's options in a build with it.
- **Audio** — volume and mute on both builds (the browser's since v3.8.2,
  `wasm_audio::set_gain`); the equalizer, stereo, per-context volumes, output device,
  sample rate, latency and rate control on the desktop only. Which of the "Game" and
  "Menu" volumes counts is asked again whenever a game is loaded or closed. Until
  v3.8.2 it was asked at startup and at the next move of a slider, so "Menu" was the
  volume games played at.
- **Emulation** — run-ahead (desktop) + rewind, plus the **Enhancements (non-accuracy)**
  group (v1.5.0 D3): `[enhancements]` disable-sprite-limit / overclock-scanlines
  (off by default, clearly labelled) and the rewind memory limit again, cross-linked from Rewind. The FDS BIOS picker closes the tab (desktop).
  That limit (v3.8.2, `[rewind] memory_mib`, 1 to 256 MiB, default 32) is what the
  "seconds" setting always was. `RewindConfig::budget_bytes` gives a file without
  the new key exactly its old budget, and the old `max_seconds` is still written,
  because an older version refuses a config without it and would start from defaults.
  This version takes a table with any of its keys left out.
  **Overclock** (v2.9.7) reaches the core: `App::apply_overclock` hands the
  configured value to `EmuCore`, and `produce_one_frame` applies
  `effective_extra_scanlines` at the top of every frame. That clamps it to
  `0..=80` and holds stock timing (0) while a movie records; from v2.9.8 a
  playing movie runs the overclock its own options record
  (`MovieUi::session_extra_scanlines`), which is 0 for every recording this
  frontend makes. Both
  netplay drive sites call `force_stock_timing` before a tick, because every
  peer must run the same timeline. A Vs. DualSystem cabinet keeps stock timing
  (ADR 0032 scopes enhancements out of dual mode). The test harness builds its
  own `Nes` and never sets it. **Disable sprite limit** reaches the core since
  v3.1.0 (`Nes::set_sprite_limit_disabled`, applied beside the v3.1.0 CPU
  overclock outside a movie session; until then the setting was inert).
  **Turn off per-game picture corrections** (v3.6.2, `[enhancements]
  disable_game_corrections`, default `false`) switches off the corrections
  in `rustynes_core::game_corrections` (ADR 0051): today *Rad Racer*'s
  coherent mid-line copy, which `Nes::from_rom` turns on for that game's dumps
  and which hides a glitch the hardware draws. `EmuCore::set_nes` captures what
  the freshly loaded console chose (`game_correction_default`), and every frame
  outside a movie session holds the console at that value unless the setting
  is ticked, so ticking and unticking it mid-game works. Movies record it
  (`HardwareOptions`, `.rnm` format 8) and netplay peers must match (the
  configuration digest). A power-on recording does not wait for that
  frame-top step: `EmuCore::prepare_power_on_recording` (v3.6.2) ends any
  playback and applies the configured CPU overclock, sprite limit and
  corrections before `MovieUi::start_recording_power_on` captures the
  options, so a setting changed while paused is the one recorded. The other
  captures taken outside `produce_one_frame` do the same through
  `EmuCore::sync_idle_player_options`: a branch recording (desktop and the
  winit browser build; the lightweight canvas build has no player options to
  sync) and every netplay handshake, whose identity comes from
  `EmuCore::netplay_identity`. The sync applies only while no movie is
  recording or playing, as the frame-top step does, so a branch from a playing
  movie keeps that movie's options. A Vs. DualSystem cabinet never gets a correction. The **Accuracy** group above it carries OAM decay and,
  from v2.9.8, **Famicom console (PPU leaves reset early)** —
  `[emulation] famicom_console` (default `false`, the NES model, byte-identical).
  `console_model_for` maps it to `rustynes_core::ConsoleModel`;
  `Nes::set_console_model` is called on every ROM load and Power Cycle (through
  `configure_console`, before the console runs), at startup, and on a
  Settings change through its own `SettingsApply::console_model` flag (not the
  `fast_dotloop` path, because `apply_ppu_hardware_config` also re-runs the
  power-on work-RAM fill). A power-cycle keeps the model inside the core. The
  model and its limits are specified in `docs/ppu-2c02.md` (§Famicom console
  model); it takes full effect from the next power-cycle or ROM load. Movies
  record it and netplay compares it (v2.9.8; see "What a movie records and a
  netplay peer must match" below). From v3.7.4 the group also carries **PPU
  open-bus decay** — `[emulation] ppu_open_bus_decay_cycles`, in NTSC CPU
  cycles (default 38,400 = 21.46 ms, the cold 2C02G `ppudecay` reading; a
  config written before the key existed loads that default). The combo box
  offers 4, 8, 12, 21, 30 and 559 ms (the last is every release before
  v3.7.4); a hand-edited value shows as itself and the core clamps it to
  1,790..=1,000,000. It is pushed through `push_ppu_hardware_config` on every
  ROM load and Power Cycle, and on a Settings change through its own
  `SettingsApply::open_bus_decay` flag (`App::apply_open_bus_decay`), since it
  writes no RAM and is safe mid-game; a live change is deferred to the next
  ROM load while a netplay session or a movie runs, because the peers agreed
  on the value and a snapshot does not carry it. A hardware option: movies record it
  (`HardwareOptions`, since `.rnm` format 9) and netplay peers must
  match it (the configuration digest). The libretro core offers the same
  six choices as `rustynes_open_bus_decay` (Emulation category), recorded in
  byte 13 of its save-state options record as a fixed code, not the menu
  index: 0 is 559 ms, because every record before v3.7.4 holds 0 there and
  ran at that decay, and 1 is the 21 ms default. From v3.8.0 the group also
  carries **Late 2A03: repeated sample fetch** — `[emulation]
  dmc_unexpected_reload` (default `false`), the unexpected reload DMA of
  `docs/scheduler.md`. It is a hardware option applied the way the open-bus
  decay is, through `SettingsApply::chip_revisions`
  (`App::apply_chip_revisions`). Beside it, **MMC5A (mapper 5)** — `[emulation]
  mmc5a` (default `false`) — selects `Mmc5Revision::Mmc5A` the same way. The
  libretro core offers both as core options, and since v3.8.2 the Android and iOS
  settings do too (`T-MOBILE-CHIP-REVISIONS`).
- **Input** — the rebind grids + Port-2 device selector, now with contextual
  **device config** (v1.5.0 D4): SNES-mouse reported sensitivity + pointer-speed
  multiplier, Arkanoid Vaus pointer-speed, and the Power Pad / Family Trainer mat
  layout side (A / mirrored B). New `[input]` fields `mouse_sensitivity`,
  `pointer_scale`, `power_pad_layout`; defaults match the prior behaviour
  (byte-identical device report / input). Plumbed through `FrameInputs` /
  `SharedInput` to the device feed in `emu.rs`.

### Menu IA

The menu bar is **File / Emulation / View / Tools / Debug / Help** (v1.3.0
reorganized the order and regrouped several items — see the per-menu notes):

- **File** — Open ROM (`F12`, native), Open Recent (MRU, missing files greyed
  out), Close ROM (v1.3.0), a **Save States** submenu (Save/Load State, Active
  Slot 0-7 radio, Save-to-Slot / Load-from-Slot, Manage States…), Take
  Screenshot + Copy to Clipboard (native), Quit. Close ROM, opening another game and
  Quit ask first when something would be lost ([below](#leaving-a-game-or-the-program-v383)).
- **Emulation** — Pause/Resume (disabled during netplay), Reset, Power Cycle,
  Frame Advance (`\`, single-steps one frame while paused), a hold-`Tab` Fast
  Forward hint, Run-Ahead selector (0-3, not in the browser), Speed presets, Region (read-only
  display), Vs. Insert Coin (`F10`, Vs. games only), FDS Swap Disk Side
  (`F9`, FDS games only; moved here from File in v1.3.0), and **Scan
  Barcode...** (v3.2.0, Datach / mapper 157 carts only), which opens the
  Datach Barcode Reader window: a digits field, a live line naming what is
  wrong with what was typed (empty, a non-digit, not 13 or 8 digits, a wrong
  check digit and the one expected; the same checks `Nes::scan_barcode`
  applies), and a Scan button (or Enter) that dispatches
  `MenuAction::ScanBarcode`. The outcome ("Scanned barcode ...", or the
  core's refusal) goes to the status line.
- **View** — Settings, Theme (Light/Dark/System + the v1.5.0 accessibility
  themes High Contrast / Colorblind-Safe), 8:7 Pixel Aspect, Hide Overscan,
  Fullscreen (`F11`, native), Window Size (1x-4x of the NES resolution, native),
  Show FPS, **Show Lag Frames** (v1.7.0 H4 — a status-bar counter of forward
  frames since ROM load in which the program polled no controller; off by
  default), Pause When Unfocused (auto-pause on focus loss), Show Menu Bar
  (`M`).
- **Tools** — Cheats, Movies (TAS: Record/Play/Branch + `.fm2`/`.bk2`
  import/export; v1.7.0 G4 also **imports** the legacy binary containers `.fcm`
  (FCEUX), `.fmv` (Famtasia), and `.vmv` (VirtuaNES) — the pre-`.fm2` TASVideos
  corpus — and stamps the matching ROM checksum (MD5 for `.fm2`, SHA-1 for `.bk2`)
  onto exports so they verify on TASVideos), **Record A/V** (v1.6.0 G; native +
  `av-record` feature), Netplay (native), RetroAchievements (native + feature),
  **Input Display** (v1.7.0 beta.5 #51 — the single consolidated controller HUD
  that covers the standard pads *and* every expansion peripheral; the former
  standalone "Input Display" + "Input Miniatures" entries were merged), Export
  Last 30s (.rnm) (v1.7.0 D1), NSF Player (moved here from Debug in v1.3.0),
  Replay / TAS (v1.5.0 C2), TAStudio (v1.6.0 A2), ROM Database, and an **HD Pack**
  submenu (`hd-pack` feature + native; folded in from the former standalone "Mod"
  menu) — which v1.7.0 G5 extends with an **HD-Pack Builder** (Build HD Pack
  (Record) → Stop & Save): an in-emulator recorder that captures the distinct
  tiles a game draws and writes a real-Mesen-`<ver>106`-format `hires.txt` +
  `tiles.png` starter pack (output-only; see ADR 0017). The loader reads the same
  real format — `[Cond1&Cond2]`-prefixed conditions + a
  `bitmapIndex,tileData,palette,x,y,brightness,defaultTile` tile line keyed on the
  CRC-32 of the 16-byte CHR `tileData` — so real third-party packs (e.g. Zelda /
  SMB HD remasters) load (ADR 0018), not just builder-authored ones.
- **Debug** — Show Debugger (a checkbox; v1.7.0 beta.5 #55 removed its `` ` ``
  accelerator — see below), Performance Monitor (moved here from Tools in
  v1.3.0), then the chip/state inspectors: CPU / PPU / APU / Memory / Memory
  Compare / OAM / Mapper / Trace Logger / Watch / Breakpoints (v1.6.0 "Studio"
  Workstream C) / Event Viewer / Lua Script, plus Cartridge Info / Header Editor
  (v1.7.0 A2) and Load/Clear Symbols (v1.4.0 D1).
- **Help** — Documentation (v1.5.0 I10; native, searchable in-app manual —
  overhauled in v1.7.0 beta.5 #53 with word-wrap, colorization, navigable
  sub-pages, and intra-doc links), Keyboard Shortcuts, About.

**Session lockout (v2.9.9, NF-11; v3.5.0).** A netplay session carries
controller input only, and a movie carries the controllers plus (since v3.5.0,
`.rnm` format 7) the non-controller inputs: expansion devices, the microphone,
Vs. coins, FDS disk changes and Datach barcode scans. So a Reset, a Power Cycle
and a state load are refused while a movie records or plays or a netplay
session runs, and a state load is also refused in RA hardcore; an FDS disk
change, a barcode scan (v3.2.0) and a Vs. coin (v3.5.0) are refused during
playback and netplay but **allowed while a movie records, which records them**.
Until v3.5.0 a recording refused the disk change and the scan too, and the
coin was asked about nowhere: the F10 hotkey inserted a coin on one netplay
peer only, which nothing then released (the emulation thread that counts the
coin down idles during netplay), so the session desynced. For the scan the
menu item is greyed with the reason on hover, the window keeps the field
editable but disables Scan and says why, and the dispatch refuses with
"Barcode scan disabled during movie / netplay". The rule is one pure function,
`session_policy::refusal` (with `session_policy::recorded` naming what a
recording carries), and every route asks it — the menu (which greys the items),
the hotkeys, the Save-States manager, the browser grid; a script's load honours
the `writes_locked` gate its `SetInput` already did. The F8 movie branch
refuses netplay, as record, play and import do. Until v2.9.9 only the menu
enforced this, so a hotkey reached the same handler unguarded.

**v1.7.0 "Forge" beta.5 — UI overhaul (#51/#52/#53/#55).** Frontend-only,
determinism-neutral (the core stays byte-identical; AccuracyCoin read 139/141 then, the two newest upstream PPU tests known gaps; 147/147 since v3.6.2).
(#51) The two input HUDs were **consolidated into one "Input Display" panel** —
the superset miniatures panel (standard pads + Zapper / Vaus / SNES mouse /
Power Pad / Family Trainer / Family BASIC / Subor keyboard / Konami + Bandai
Hyper Shot / Four Score) kept its capability and took the "Input Display" name;
the old standalone panel + its `ToolPanel::InputDisplay` were removed. (#52) The
menu bar was audited for full v1.7.0 coverage and every entry carries a
Font-Awesome glyph; new recording state (TAS movie REC/PLAY, A/V REC, HD-Pack
REC) and the rich netplay read-out are surfaced in the bottom status bar. (#55)
The **debugger toolbar HUD was removed** (every panel opens from the menu bar
now); its only distinct content was the long-form RetroAchievements read-out, so
the freed backtick (`` ` ``) key now **toggles the status-bar RA display between
its compact and long-form variants** (the overlay is toggled from Debug → Show
Debugger).

**v1.5.0 "Lens" Workstream I — native-UI fixes + menu overhaul.** Frontend-only,
determinism-neutral. Headline items: the **Fast Forward** (`Tab`) and **Frame
Advance** (`\`) global hotkeys now fire even when egui claims the key for menu /
widget focus navigation — the keyboard gate routes *system hotkeys only* through
`InputState::handle_system_key` (never the NES controller) on the egui-busy path,
while a genuinely focused text field still blocks everything (I2); the Emulation
menu enables Frame Advance only while paused and shows a live Fast-Forward state
instead of a permanently-greyed hint. **Copy Screenshot to Clipboard** holds a
persistent `arboard` handle so the image survives on X11 / Wayland (the clipboard
is owned by the live process), fixing the silent no-op + false success toast
(I1). **Tools -> ROM Database** opens standalone now that the locked-render
predicate (`DebuggerOverlay::any_nes_tool_open`) lists every `nes`-reading tool
panel — Cheats, the ROM Database editor, *and* (v2.2.0) the read-only ROM Info
browser (I6). **Tools -> ROM Info** (v2.2.0 "Capstone",
`debugger::rom_info_panel`) is a purely observational companion to the ROM
Database editor: for the loaded ROM it surfaces the two dump-identity CRC32 keys
(the header-excluded game-DB key + the full-file **No-Intro** key), the SHA-256,
the effective per-game database entry (title / mapper / region / mirroring /
submapper), and the decoded cartridge header read straight off the running `Nes`
(mapper id, region, PRG-ROM / CHR-ROM sizes; "CHR-RAM" when there is no CHR ROM).
It takes `&Nes` (read-only) — it never mutates the emulator, never writes the DB
overlay, and the deterministic core never consults it. No bootgod / nescartdb
board table is vendored, so the panel is honest about surfacing only the per-game
DB + the header rather than implying provenance it does not carry. The **RetroAchievements**
readout moved into the bottom status bar between the emulator-state label and the
FPS counter (I7). The **Keyboard Shortcuts** window reads the live `[input]` /
`[input.system]` bindings with a Player/device selector (I9). The **Input
Display** uses a per-group palette (D-pad green / Select-Start yellow / B-A
Nintendo red) (I5; the two HUDs were later merged into one "Input Display" panel
in v1.7.0 beta.5 #51). Since v3.8.3 the shortcuts window also has the speed keys and the
microphone, and shows the Power Pad and Family BASIC keys as they are bound. Settings: the
Shaders "Shader stack" header defaults open, the Input tab auto-saves every
control in both the Settings window and the standalone window, and the old "Save
to disk" button is now "Export config..." (I3).

Tools surfaced this way appear as **floating windows without** opening the
`` ` `` debugger overlay. Menu items carry their accelerator hint from the
live `[input.system]` binding.

Each top-level menu and its items are prefixed with a **Font Awesome 6 Free
Solid** glyph (v1.2.0 Workstream H3; the `GeraNES` `withMenuIcon` model). The
icon font (`crates/rustynes-frontend/assets/fonts/fa-solid-900.ttf`, SIL
OFL-1.1) is embedded with `include_bytes!` and registered once in
`DebuggerOverlay::new` via `crate::icons::install` as a trailing egui fallback
family, so ordinary text is unaffected and a missing glyph degrades to a box.
The glyph codepoint constants live in `crate::icons::glyph`. The full font fits
the 5 MiB gzip wasm budget, so the **same full font ships on native and both
wasm flavours** — there is no per-target subset (the `wasm-canvas` embed has no
egui menu and is unaffected).

The text fonts beneath that fallback are egui's own, and since egui 0.37
(v3.4.0) which of them `egui::FontDefinitions::default()` contains is set by
egui's cargo features rather than by this code. The workspace enables
`monochrome_emoji_fonts` (which implies `default_fonts`), the same set egui
0.36's defaults loaded: Ubuntu-Light and Hack for text, plus `NotoEmoji-Regular`
and `emoji-icon-font`, the only fonts carrying the media and file glyphs the NSF
player, replay panel and TAStudio draw (U+23EE, U+23F9, U+1F4BE and six more).
`crate::icons::definitions` builds the complete set, and
`icons::tests::the_shell_font_set_covers_every_glyph_the_ui_draws` lays out
every non-ASCII glyph the frontend's string literals use against it, in both
families, because a missing font compiles cleanly and shows only as boxes in a
rendered frame. Three panel glyphs have no font in the set and render as boxes,
as they did before: U+2442 (replay panel) and U+FF0B / U+FF0D (TAStudio).

### Accessibility (v1.5.0 "Lens" Workstream E)

Frontend-only, additive, off-by-default — the shipped / native / `no_std` / wasm
builds stay byte-identical and AccuracyCoin holds 139/141 (the two newest upstream PPU tests are known gaps). Three features:

- **UI scaling (`[ui] zoom_factor`, default `1.0`).** Scales the entire egui
  shell (menu bar, Settings, debugger panels, fonts) by calling
  `ctx.set_zoom_factor` once per frame in the render loop (the call is a no-op
  when the value is unchanged). The emulated NES image is a raw framebuffer blit,
  *not* egui content, so it is unaffected — gameplay and determinism are
  untouched. Surfaced as a **UI scale** slider (50%-300%, 5% steps) with a Reset
  button in **Settings -> Video -> Accessibility**; the value is clamped to
  `UiConfig::ZOOM_MIN..=ZOOM_MAX` on apply and persisted.
- **Accessibility themes.** `AppTheme` is extended past Light/Dark/System with
  **High Contrast** (`high-contrast`) and **Colorblind-Safe** (`colorblind`).
  `ui_shell::apply_theme` builds each from a stock `egui::Visuals` base: High
  Contrast pushes every foreground/background pair to WCAG 2.1 AA/AAA ratios
  (near-black panels, near-white text, a bright-cyan accent, bold focus strokes)
  for low vision; Colorblind-Safe uses the deuteranopia/protanopia-friendly
  Okabe-Ito palette for the selection/hover/active accents so the focus cues
  never collapse to an ambiguous red-green pair. Both selectors (the **View ->
  Theme** menu and the Settings combo) iterate `AppTheme::all()` so they can
  never drift. The themes are applied only on change (the existing `last_theme`
  cache).
- **Keyboard-only navigation.** egui's menu bar and Settings are already
  Tab/arrow/Enter navigable; the gap was modal dismissal, since `egui::Window`'s
  close `X` has no key equivalent and the app's Esc/Quit binding is suppressed
  while a shell window is open (`shell_window_open` in the app keyboard gate). The
  `ui_shell::esc_closes` helper consumes a pressed `Esc` during the egui pass and
  clears the window's `open` flag, giving **Settings / About / Keyboard
  Shortcuts** a consistent keyboard escape hatch.

### Internationalization (i18n, v1.7.0 "Forge" Workstream H5)

Frontend-only, additive, English-by-default — with the default locale every
label is byte-identical to v1.6.0. (At v1.7.0 AccuracyCoin held 139/141; the two
PPU gaps closed at v2.0.3, the re-synced catalog read 144/144 from v2.6.18,
146/146 from v3.1.0 (whose re-sync showed the 144/144 had hidden a
masked failure), 147/147 from v3.6.2 (upstream `66e87112`), and 147/147 at
upstream `a4807f1` since v3.7.3.) See
ADR 0023 for the rationale (why a hand-rolled catalog over Fluent/ICU/`rust-i18n`
and the wasm size budget).

The layer lives in `crate::i18n`:

- **Compile-time string catalog.** A `Key` enum names every translatable
  string; one `const fn` per locale (`english`, `spanish`) `match`es `Key` to a
  `&'static str`. There is no runtime file I/O, no parser, no extra dependency —
  the strings are read-only data baked into the binary, which keeps the wasm
  bundle inside the `scripts/wasm_size_budget.sh` 5 MiB gate. Since v2.9.7 all
  of it is generated by one `catalog!` table in `i18n.rs`, one row per key
  (`Key => "english", Some("spanish");`), which also emits `Key::ALL`; the
  coverage tests iterate that list, so it cannot miss a key.
- **Parameters.** A string built with `format!` becomes a keyed *template*
  with positional `{0}`, `{1}`, ... placeholders, filled by
  `tr_fmt(key, &[&arg, ..])` or the `tf!(Key, arg, ..)` macro. The English
  template is the old format string with its holes numbered, so the English
  output is unchanged; positional holes let a translation reorder its
  arguments. That is the whole mechanism — no plurals, no named arguments — and
  a malformed placeholder is copied through as text rather than panicking. A
  test checks that each Spanish template uses exactly the English template's
  placeholders.
- **Resolution.** `tr(key) -> &'static str` resolves against the current
  process-global locale; the `t!(Key)` macro is sugar for it (`crate::t!(MenuFile)`
  == `crate::i18n::tr(crate::i18n::Key::MenuFile)`). `tr_in(locale, key)` is the
  explicit form used in tests.
- **English fallback.** `Locale::English` is the `Default` and the universal
  fallback. The English catalog defines a value for *every* key; a non-English
  catalog may return `None` for an untranslated key, which `tr_in` resolves to
  the English string — so a partial translation degrades gracefully per string.
- **Selection + persistence.** The active locale is `[ui] locale` (TOML,
  `#[serde(default)]` → English, so older configs are unchanged). It is published
  to the i18n global via `i18n::set_locale` once at startup and every frame in the
  render loop (a relaxed atomic store), and surfaced as a **Language** combo in
  **Settings -> Video -> Display** next to the Theme picker. Because egui
  re-renders every frame and each converted call site reads `tr(..)` fresh, a
  language change takes effect on the next frame with no explicit invalidation.

**Scope (v2.9.7 "Tandem").** v1.7.0 wired the menu bar's top level, the
Settings title/tabs and the status-bar state words. v2.9.7 extends that to
every **user-facing panel**, by maintainer decision: the whole shell
(`ui_shell.rs`: menus, status bar, Settings chrome, the Welcome, About and
Keyboard Shortcuts windows), the Settings sections (`debugger/settings_panel.rs`),
input bindings (`debugger/input_rebind_panel.rs`), netplay (native
`debugger/netplay_panel.rs` and the browser lobby `wasm_lobby.rs`), cheats
(`debugger/cheat_panel.rs`), ROM Info (`debugger/rom_info_panel.rs`) and the
header editor (`debugger/header_editor.rs`). The catalog holds 686 keys at
v3.8.3 (647 at v3.8.2), of which 684 have a Spanish string (the two by-design
fallbacks, "Shaders" and "Audio", are loanwords). **Debugger-internal panels stay English** — CPU, PPU,
APU, memory, watch, trace, TAStudio, provenance, perf and the rest — and so do
the Debug-menu entries that open them, so each entry matches the English
window it opens. The Tools menu is different: it is the user's menu, so its
entries are translated even where the tool window they open (the Audio
Mixer, the Latency Oracle, Pixel Provenance and so on) is still English.

Deliberately left untranslated in the converted files: proper nouns and
product names (RustyNES, DoubleGate, Four Score, Power Pad, Family Trainer,
Famicom Disk System, Game Genie, RetroAchievements, TAStudio, BasicBot, Konami
and Bandai Hyper Shot, the "Precise. Pure. Powerful." tagline), formats and
standards (iNES, NES 2.0, NTSC, PAL, Dendy, SHA-256, CRC32, H.264/H.265/VP9,
the x264 preset names, `.pal`, `.fm2`, `.srt`), NES hardware terms (Mapper,
Submapper, PRG/CHR-ROM/RAM, Trainer, DMC, the A/B/Select/Start button names),
key names, units and numbers, and glyph-only buttons. Values that come from
another module's `label()` (theme names, shader-pass names, Power Pad layout
names) render as those modules print them; they are outside this scope. One
side effect to know about: egui derives a window's and a collapsing header's
identity from its title, so switching language resets the remembered position
or open state of a translated window once.

**The Spanish is machine-drafted and awaits native review.** Every Spanish
string added at v2.9.7 was drafted by machine translation in neutral Latin
American / international Spanish; the same note sits above the `catalog!`
table and on the generated `spanish` catalog. Treat it as a first draft that a
native speaker should read through before it is called finished.

To convert a further string:

1. Add a row to the `catalog!` table in `i18n.rs` whose **English** value is
   the *verbatim* current literal (for a `format!`, the format string with its
   holes numbered `{0}`, `{1}`, ...), with the Spanish translation or `None`.
2. Replace the literal at the call site with `crate::t!(TheKey)`, or the
   `format!` with `crate::tf!(TheKey, arg, ..)` (or `crate::i18n::tr(Key::TheKey)`
   when the key is computed).

A `None` Spanish entry fails `spanish_covers_every_user_facing_key` unless the
key is added to `SPANISH_FALLBACK_BY_DESIGN`, so a new key cannot ship
untranslated by accident. Until a string is converted it renders its literal
exactly as before.

### Chip panels vs tool panels

The panels split by what they need:

- **Tool panels** (`ToolPanel`: Cheats, Settings, Netplay, Cheevos, Perf,
  Input, GameDb, RomInfo, …) render whenever open, with the deep overlay off.
  `OpenPanel` sets the flag without forcing the overlay visible. (Cheats, the
  ROM Database editor, and the read-only ROM Info browser read the `Nes`, so
  the render path takes the locked branch — `any_nes_tool_open` — when any of
  them is open.)
- **Chip panels** (`ChipPanel`: Cpu, Ppu, Oam, Apu, Memory, Mapper) need
  `&mut Nes` and a per-frame core poll, so they render only while the overlay
  is visible. `OpenChipPanel` therefore forces the overlay visible.

### Pixel Provenance

**Tools → Pixel Provenance** pins one screen pixel and reports its whole causal
chain — the dot and scanline that emitted it, the layer that won priority, the
nametable / attribute / pattern addresses of the tile actually on screen, the
palette entry, and the CPU instruction and cycle that last wrote each of those
bytes. Spec: [`pixel-provenance.md`](pixel-provenance.md).

Two frontend details belong here rather than in the spec:

- **Selecting a pixel is a raw winit click, not an egui `Response`.** The NES
  image is a wgpu letterbox blit drawn under the egui shell, not a widget, so
  there is nothing to hit-test. `WindowEvent::MouseInput` converts the cursor
  with `gfx::window_to_nes_pixel` and calls `DebuggerOverlay::set_provenance_pick`
  — guarded by the same `wants_egui_input` check that keeps a menu click from
  firing the Zapper, and only while the panel is open. The X/Y spinboxes remain
  for exact coordinates.
- **`gfx::window_to_nes_pixel` is the inverse of the blit, derived from the same
  `BlitTransform` the shader uniform is built from.** A picker that re-derived
  the letterbox independently would be a second source of truth that drifts
  silently and reports a neighbouring pixel's causal chain as fact. It returns
  `None` on a letterbox bar, which is load-bearing in both callers: the picker
  must not pin a pixel the user did not click, and the **Zapper** must read a bar
  as "no light". The Zapper's own mapping was a full-window stretch until v2.3.6
  — its comment claimed bars read as off-screen while in fact every bar position
  mapped onto a real, wrong NES pixel — and now shares this converter. The Vaus
  paddle deliberately keeps its full-window sweep: a knob has no off-screen
  state, and how far the hand travels per turn is a feel decision.

### Latency Oracle and RAM Atlas (Tools → Analysis, v2.3.6)

Two panels over `rustynes-probe`, the deterministic re-simulation engine. Specs:
[`latency-oracle.md`](latency-oracle.md), [`ram-atlas.md`](ram-atlas.md). Four
frontend details belong here rather than in those specs:

- **Both drive the emulator, so both run their work AFTER the egui render.** The
  action is requested by setting a flag in the panel state during `body`, and
  executed by the caller once the viewport closure has returned. `nes` is
  therefore never captured by a closure that may run inside a detached viewport —
  the same deferred shape `BasicBot` uses.
- **Both snapshot, act, and `restore_quiet`.** The loud `Nes::restore`
  additionally clears the rewind ring, which is right for a state loaded from
  elsewhere and wrong for a snapshot taken from this timeline moments earlier.
  `Probe::run_uncounted` does the same per trial, and suppresses rewind capture
  for the trial's duration via an RAII guard so a panic cannot leave capture
  switched off on a `Nes` the caller keeps using.
- **Results are ROM-bound and cleared through one hook.**
  `DebuggerOverlay::clear_rom_bound_analysis` is called from all three ROM
  transition sites in `app.rs` (`close_rom`, `load_rom_from_path`, and the wasm
  `RomLoaded` path), beside `clear_tas_editor`. One hook rather than one call per
  panel, deliberately: the Latency Oracle shipped without a clear and needed a
  review to catch it, and the Pixel Provenance panel had the same defect in
  another form, so the next ROM-bound panel should be one line from correct rather
  than one omission from wrong. Clearing the Latency Oracle's queued Apply depth
  matters more than clearing its report — a stale report is cosmetic, a stale
  `pending_apply` is one click from applying a depth measured on another
  cartridge.

  **v2.3.9 widened this from "analysis results" to "anything bound to the
  cartridge", after the hook was found to be missing the one member of the set
  that could do damage.** Both memory panels' *freezes* feed the app's raw-cheat
  overlay, which is applied after every frame, and neither panel was registered
  with the hook — so a byte frozen while playing one game went on being written
  into the next, every frame, at an address that means something else there. That
  is not a stale label; it is an active write into the wrong game, and it is the
  reason the hook now covers every panel rather than the ones whose output looked
  analytical.

  The rule the sweep settled on, and the one a new panel should be measured
  against: **derived output is discarded, user-authored input is kept, and only
  input that actively *writes* is neutralised.** So RAM Search baselines,
  reconstructed call stacks, access counters and debug telemetry are cleared —
  they describe a cartridge that is gone — while watch lists and breakpoints
  survive, because the user typed those and would have to retype them. Breakpoints
  stay *armed*: a breakpoint halts, which is visible and recoverable, where a
  freeze writes, which is silent and continuous. The asymmetry is the whole point
  of the rule.

  Two negatives are recorded here because establishing them cost time and the next
  reader would otherwise re-derive them: the **header editor looks ROM-bound and is
  not** — it is a standalone file tool that operates on a path, not on the loaded
  cartridge — and the event panel, trace status and HD-pixel coordinates are
  per-frame state or preferences, rebuilt or intentionally persistent rather than
  carried across a transition.
- **The RAM Atlas address list is virtualized** (`ScrollArea::show_rows`). With
  untouched addresses shown it is 2,048 rows, and building that many selectable
  labels per frame is a cost with no purpose. Virtualization needs a uniform row
  height, so the evidence pane sits below the list rather than inline under its
  row — which also stops the detail shifting the rows around it when opened, and
  keeps it visible while scrolling.

### Pause and fullscreen

Pausing parks the emu thread (no `EmuFrame` pings), so the shell keeps
repainting on input via `egui_wants_repaint` and draws a translucent
centred **PAUSED** overlay. Fullscreen is a native borderless window mode
(`F11`); the menu item is a read-only mirror that emits `ToggleFullscreen`.
A key or mouse button that is let go counts wherever the keyboard and the pointer are by
then (v3.8.3): a window, menu or text field that opened while it was down swallowed the
release, and the game saw it held until it was pressed again. When the window loses the
focus everything held on the keyboard and the mouse is let go; a gamepad stays as it is.

Optional **pause-on-focus-loss** (`[ui] pause_on_focus_loss`, default off)
auto-pauses on a `WindowEvent::Focused(false)` and auto-resumes on regaining
focus, leaving a manual pause and netplay sessions untouched.

### Fast-forward and frame-advance

Two playback quality-of-life keys ride alongside rewind: **fast-forward**
(hold `Tab`) runs the emulator unthrottled in a bounded back-to-back burst
with audio muted (a `None` audio sink) so the producer never overruns the
ring (each frame's samples are still taken from the console and dropped,
`EmuCore::take_audio`: until v3.8.2 they stayed in the console, there and with no
audio device, and played late once a sink returned); **frame-advance** (press `\`) single-steps exactly one frame, meant for
use while paused. Both are default-bound in `[input.system]` and rebindable.
Under RetroAchievements hardcore (v3.4.0) frame advance and every speed below
100% are refused; fast forward stays (see "Hardcore mode" below).

## Input

Keyboard mapping (default — every binding is rebindable in `config.toml`
or via the in-app rebind modal in the debugger overlay):

| NES button | Player 1 key | Player 2 key |
|------------|--------------|--------------|
| A | `Z` | `Q` |
| B | `X` | `E` |
| Select | `RShift` | `L` |
| Start | `Enter` | `P` |
| Up | `ArrowUp` | `W` |
| Down | `ArrowDown` | `S` |
| Left | `ArrowLeft` | `A` |
| Right | `ArrowRight` | `D` |

Gamepads: `gilrs` maps standard button layouts. South = A, East = B,
Back = Select, Start = Start, dpad = dpad. Each physical pad is assigned a
player port the first time it sends an event: the first pad drives Player 1
(alongside the keyboard), the second Player 2, the third and fourth Players 3
and 4 (Four Score); a fifth concurrent pad is ignored. **Unplugging a pad**
(v2.9.2, audit AUD-07) releases every button and stick direction it was holding
and frees its port, so nothing stays latched on the console and the next pad
plugged in takes the freed port (a pad reconnected before any other appears gets
its old port back). Before v2.9.2 a disconnect did neither: held bits stuck
until the pad reappeared, and because gilrs gives a different device a new id,
four distinct pads coming and going filled every port for the rest of the run.

System hotkeys (rebindable via `[input.system]`):

- `F1` — save state to the current slot
- `F4` — load state from the current slot
- `F5` — hold to rewind
- `F2` — soft reset
- `F3` — power cycle
- `F6` / `F7` / `F8` — TAS movie record / play / branch
- `F9` — swap FDS disk side (FDS games)
- `F10` — insert a Vs. System coin (Vs. games)
- `[` / `]` — restart the ghost race / turn the ghost off (v3.8.2, desktop). `race_key`
  in `app/race_ops.rs` refuses a restart once the game has left the run
- `F11` — toggle borderless fullscreen (native)
- `F12` — open a different ROM via the system file dialog
- `M` — toggle the menu bar
- `Esc` — exit fullscreen if fullscreen, otherwise quit (which asks first if something is
  not saved)
- `` ` `` (backtick) — toggle the status-bar RetroAchievements read-out between
  its compact and long-form variants (v1.7.0 beta.5 #55; it formerly toggled the
  debugger overlay, which now opens from Debug → Show Debugger)

ROMs can also be loaded by **dragging a `.nes` file onto the window**.

**Turbo / autofire** (`[input] turbo_a` / `turbo_b`, Settings → Input). The A
and/or B button can rapid-fire while held; `[input] turbo_period` sets the
frames per on/off half-cycle. Off by default (empty mask = byte-identical
input). The strobe is keyed on the emulated frame number (`Nes::frame()`) and
applied where input meets the NES — in `EmuCore::latch` and on the local input
in both netplay paths — so the gated bits are what get latched / recorded /
sent: deterministic and rollback / TAS / netplay-safe. The native and
`wasm-winit` paths apply it; the lightweight `wasm-canvas` embed does not.

**Opposing directions / SOCD** (`[input] allow_opposing_directions`, Settings →
Input "Allow opposing directions", v2.9.2, audit AUD-08). A real NES pad's
D-pad is one rocking cross and cannot report Up and Down, or Left and Right, at
the same time; a keyboard, hitbox or worn pad can, and games that never expected
the combination glitch on it. By default (`false`) live input is **neutrally
cleaned**: both halves of an opposed axis drop to neither, each axis on its own
(Up + Left + Right reads as Up), and every other bit passes through, so input
with no opposition is bit-identical to before. The union of all live sources is
cleaned, not each source alone: `InputState::player` cleans keyboard + gamepad +
stick together, and `App::frame_inputs` cleans again after folding in the
on-screen virtual pad (native) or the browser touch overlay and Gamepad API
(`wasm-winit`); the pure rule is `input::socd_neutral`. So are the two pads that press the
cabinet's buttons beside the Vs. System's light gun (v3.8.4). Setting the option to
`true` passes both bits through. **Only live physical input is cleaned.** Movie
playback, TAStudio, Lua `setInput` overrides and the inputs netplay peers send
are applied after (or instead of) the live latch and never pass through the
cleaner, so recorded and remote streams replay exactly as written. A movie
*recorded* with cleaning on records what the console saw, the cleaned mask. The
local player's netplay input is live input and is cleaned before it is sent.
The lightweight `wasm-canvas` embed has no settings and does not clean.

**NES Power Pad.** The Power Pad / Family Fun Fitness mat is selectable as the
player-2 expansion device (Settings → Input "Port 2 device"). Its 12 mat
buttons default to a left-hand grid (`1`–`4` / `Q W E R` / `A S D F`, chosen to
avoid the P1 and system-speed keys) and implement the dual-8-bit-shift-register
serial protocol on `$4017`. Off by default (standard controller), so the
default + Four Score paths stay byte-identical. Native (keyboard mat keys) +
both wasm frontends (v1.2.0 Workstream F2: the touch-overlay Power Pad mat,
fed through the same late-latch — see "Touch controls" below). Rebindable mat
keys are a follow-up.

**Touch controls (wasm)** (v1.2.0 Workstream F1 + F2). The browser build adds a
translucent Pointer-Events touch overlay (pure DOM/CSS in `web/index.html`, with
the `wasm_touch.rs` bridge) — an on-screen D-pad / A / B / Start / Select, a
selectable target port (player 1–4, for Four Score), and a 12-button Power Pad
mat. The overlay translates `pointerdown`/`pointerup`/`pointercancel` into a
`Buttons` mask (and a Power Pad mat mask) and pushes them through the
`rustynes_touch_*` bindings into a thread-local that BOTH wasm frontends read at
the SAME deterministic late-latch a keypress uses: the `wasm-canvas` embed folds
it into its per-frame `set_buttons` / `set_power_pad` call, and the `wasm-winit`
path ORs it into `FrameInputs` so it flows through `EmuCore::latch` exactly like
a keyboard bit. Touch input is therefore recorded/replayed identically by TAS
movies + netplay and adds no new determinism surface. Hidden by default (the
"Touch controls" checkbox reveals it), so the desktop keyboard UX is unchanged;
the native build is byte-identical (all touch state is wasm-only).

**Capstone peripherals (v2.2.0).** Three input-path additions, all additive so
the default (no-device) input path stays byte-identical:

- **Famicom microphone.** The hardwired second Famicom controller's push-to-talk
  microphone is surfaced on **`$4016` bit 2** (a `$4016`-only signal — it never
  touches `$4017`), driven by `Nes::set_microphone(pressed)`. The frontend maps a
  hold-to-talk key to it; games such as *The Legend of Zelda* (killing Pols
  Voice) and *Kid Icarus* poll it. Default (mic released) leaves the `$4016` read
  byte-identical to a stock NES, so the standard controller path is unaffected.
  The mic is a transient live signal (like a held button), released on
  power-cycle.
- **Family BASIC keyboard.** The full `9 × 8` positional keyboard matrix
  (`FamilyKeyboardState`, and the Subor clone) is selectable as the port-2
  expansion device; host keys map onto the 72-key matrix (row-select via the
  `$4016` strobe + column-half on `$4017`). The default layout is
  `input::FAMILY_KEYBOARD_DEFAULT_KEYS` (`family_keyboard_index` looks a key up
  in it); since v3.5.0 (`FE-07`) the live layout is the rebindable
  `[input.device_keys] family_keyboard` (`InputState::family_keyboard_positions`),
  and the microphone key and the 12 Power Pad mat keys are rebindable beside it
  (`input::DeviceKeyMap`, Settings -> Input -> Device keys). The table is
  `#[serde(default)]` and written only when it differs from the defaults, so an
  untouched config loads and saves byte-identically. Tests:
  `the_default_device_keys_are_the_old_fixed_layout`, the three rebound-key
  tests in `input.rs`, `device_keys_load_partially_and_round_trip`,
  `device_slots_write_and_clear_the_device_keys`. Not unit-reachable: the
  `app.rs` key-event hunk that feeds `family_keyboard_positions` into the
  matrix, and the panel's rendering (manual check: rebind a keyboard position
  with Family BASIC selected and type the key in BASIC).
- **The Vs. System's light gun (v3.8.4).** In a Vs. System game "Zapper" means the cabinet's
  own gun, and a game whose header asks for it gets it without a choice (`emu::device_for`);
  the mouse aims, the left button shoots, and the status line says so (`app::vs_notice`). It
  shares everything below with the Zapper; its report is in
  [`input-devices.md`](input-devices.md#the-vs-systems-light-gun-v384).
- **Zapper light-timing.** The photodiode now integrates a **3×3 aperture**
  (field-of-view) around the aim point rather than a single pixel, asserting
  light only when ≥2 pixels cross the luma threshold (`ZAPPER_APERTURE_*`). This
  hardens detection against sub-pixel aim error and PPU edge noise while
  remaining a deterministic, pure function of the presented framebuffer (no
  save-state change). A palette file is what the player looks through: the gun sees the
  chip's own colours (`Ppu::light_at`, v3.8.3), so one cannot blind it or change how a
  movie plays. The finer ~19-26-scanline photodiode temporal hold is
  below the per-frame sample resolution of the frame-granular model, which is
  why that model is no longer the default (below).

  **v2.2.3 A3 — the beam-relative temporal model, default ON since v2.3.6.**
  That refinement landed as `Nes::set_zapper_temporal_light`, shipped off in
  v2.2.3-v2.3.5 and promoted to the default in v2.3.6 (`SystemBus::new`
  initialises it `true`; the core rustdoc on `set_zapper_temporal_light` says
  so). With it on,
  the light bit is derived from where the CRT beam is at the moment of the
  `$4016`/`$4017` read rather than from the completed frame: dark before the
  beam paints the aim row (this frame has not drawn it yet), lit for the
  `ZAPPER_LIGHT_HOLD_SCANLINES` photodiode hold, dark once the capacitor
  drains. The frame-granular model structurally cannot express this — it returns
  the same answer at every scanline of the frame.

  It holds **no extra state**: light is derived on demand from
  `(framebuffer, aim, scanline)`, so it adds nothing to serialize and cannot
  desync a save state or a netplay rollback. Both models share one aperture
  test, so they can differ only in *when* they sample, never in what counts as
  light. One consequence is physically correct rather than a compromise: the
  aperture rows *below* the beam still hold the previous frame's pixels, which
  is exactly what the sensor sees.

  **Why it was promoted (v2.3.6).** Until v2.9.0 this section still read "It
  stays opt-in because there is **no pass/fail light-gun test ROM** to
  adjudicate it. Promoting it would change output with no oracle able to
  confirm the change is an improvement" — three releases after the promotion
  (re-audit NC-08; the core audit's §4.7 had corrected the rustdoc and missed
  this page). The reasoning was also wrong on its own terms: the premise that
  "supported light-gun titles re-poll every frame, so frame-granular aperture
  sampling suffices" was false, and the game itself was the oracle. *Duck
  Hunt* requires the gun to see nothing for one frame and a bright spot in the
  next; the frame model, which answers every read in frame N with frame N-1,
  gave it the exact inverse, so the shot was discarded before hit-testing and
  **nothing could ever be hit**. Measured on the same ROM, aim and inputs: the
  frame model scores 000000 with the duck still flying, the beam-relative model
  000500 with the duck hit. `set_zapper_temporal_light(false)` restores the
  frame-granular behaviour.

**Browser save-states + movies (wasm)** (v1.4.0 Workstream E). The browser
build reaches native QoL parity for two persistence features:

- **TAS movie `.rnm` I/O (E1).** Both wasm frontends bind the native F6/F7/F8
  movie hotkeys. F6 toggles recording (a power-on `MovieRecorder`); stopping
  serializes the `.rnm` and triggers a `Blob` download (the browser has no
  `rfd` save dialog). F7 toggles playback by `.click()`ing a hidden
  `<input accept=".rnm">` from within the keydown gesture; the selected bytes
  are `Movie::deserialize`d, `seek_to_start`ed, and replayed. F8 branches the
  current state into a new recording. Both frontends reuse the
  target-agnostic `MovieUi` state machine and the `wasm_io` Blob-download /
  file-picker helpers, so the browser records/replays the SAME deterministic
  `.rnm` format byte-for-byte as native (the `wasm-winit` path wired this on
  the unified `App`; v1.4.0 E1 folds the same hooks into the `wasm-canvas`
  embed's single-latch rAF loop).
- **IndexedDB save-states (E2).** Browser save-states moved off `localStorage`
  (string-only, ~5 MiB, base64-bloated) onto **IndexedDB** (`wasm_idb.rs`):
  binary `Uint8Array` blobs in the `rustynes`/`save-states` store, keyed by
  `"<rom_sha256_hex>:slot<N>"`, holding the exact `Nes::snapshot()` blob the
  native filesystem slots do (same `THM` thumbnail section). IDB is async, so
  the API is `async fn`-shaped (each `IdbRequest` Promise-wrapped + awaited via
  `JsFuture`) and the F1/F4/menu handlers drive it through
  `wasm_bindgen_futures::spawn_local` — never holding the emu lock across an
  `.await`, and re-checking the ROM SHA after the read in case the user swapped
  games mid-load. `localStorage` stays as a fallback (private-mode / IDB-blocked
  browsers) and a one-time migration source. **File → Manage States…** now
  works in the browser too via `wasm_save_states.rs`, an egui thumbnail grid
  (the wasm analogue of the native Save-States manager) populated by an async
  slot scan and rendered in the same egui `extra` closure as the netplay lobby.
  wasm-only; native + the desktop save-state format are byte-identical. The
  on-device record/replay + IDB-grid behavior can't be headlessly CI-verified —
  it carries a maintainer on-device manual-verify like the v1.2.0 F1/F3 items.

**Input Display panel.** A read-only tool panel
(`debugger/input_miniatures_panel.rs`) that draws a live diagram of every
connected input device — a stylized NES controller per active player (D-pad,
Select/Start, B/A; P1+P2, and P3/P4 with Four Score) **plus** whatever expansion
peripheral is on a port, in the place of that port's pad, port 1's first (Zapper, Arkanoid Vaus, SNES mouse, Power Pad /
Family Trainer mat, Family BASIC / Subor keyboard, Konami / Bandai Hyper Shot,
and since v3.7.4 the Hori Track and the Network Controller keypad) —
with each held button / axis lit. Open from **Tools → Input Display**. v1.7.0
beta.5 (#51) consolidated the former standalone "Input Display" + "Input
Miniatures" panels into this one superset panel. Useful for TAS authoring and
streaming; it reads the same host-side input snapshot the emulator is fed
(`DebuggerOverlay::set_input_display`), so it is frontend-only with no core or
determinism impact.

**v3.7.4 devices (IN-2 / IN-3 / IN-4).** Spec: [`input-devices.md`](input-devices.md).

- **Hori Track.** Chosen in the device selector as "Hori Track" (port 2,
  `$4017` D1). Mouse motion drives the two axes (4 host pixels a step, clamped
  to -8..=7), with the rotation switch at R: axis 1 points left, axis 2 down.
  The P1 bindings drive its embedded pad, and the left and right mouse buttons
  add A and B.
- **Network Controller.** Chosen as "Network Controller (port 1)". It is the
  one selectable device on port 1 (`$4016` D1), and it leaves port 2 to the
  standard pad. The P1 bindings drive its standard buttons. The numeric keypad
  drives its keys: `0`-`9`, `*` (Multiply), `#` (Divide), `.` (Decimal), `C`
  (Subtract), and End (Enter) (`input::NETWORK_CONTROLLER_KEYS`).
- **Data Recorder.** **Emulation → Data Recorder** (shown with a ROM loaded)
  has these items:
  - Attached, Play, Record, Stop and Rewind. A movie records these, so they
    are allowed while one records (`TimelineAction::TapeTransport`) and
    refused during playback or netplay.
  - Load Tape (WAV), which changes the medium. It is refused while a movie
    records or plays and during netplay (`TimelineAction::TapeLoad`).
  - Save Tape (WAV), which writes the tape, including a recording in
    progress, through `write_atomic`.

  The two WAV items need a native file dialog and are not shown on the web
  build. Switching to or from the Network Controller also unplugs the device
  left on the other port, on the per-frame path as on a config change.

  Pair the recorder with the Family BASIC keyboard as the port-2 device.

**Input gating.** Emulator key/mouse input is suppressed when egui consumed
the event, when a settings text field is focused (`wants_egui_input`), or when
a menu / popup / modal window is open (`shell_is_capturing` plus the
shell-window flags) — so clicking a menu or typing in a field does not also
drive the NES controller. The late latch publishes the held input into the
lock-free `SharedInput` for the emu thread to read immediately before
`run_frame`.

## Debugger panels (egui)

Toggled from **Debug → Show Debugger** (v1.7.0 beta.5 #55 removed the `` ` ``
accelerator and the toolbar HUD entirely). Opening the overlay shows the chip
sub-windows the user has opened from the Debug menu; there is no longer a
"debugger toolbar" — the read-outs it used to carry (frame / cycle / FPS /
movie / disk / netplay / RA status) all live in the bottom status bar now. The
panels are read-only: they never advance emulator-visible state, polling the
inspection API on `rustynes_core::Nes` once per visible frame.

- **CPU**: registers, current instruction, disassembly window (scrollable), step-instruction button, a **Breakpoints** section — exec/PC breakpoints (armed toggle, hex add, per-row remove, clear); when the program counter reaches one, emulation pauses and the CPU panel opens on the stopped PC — and (v1.4.0 Workstream D) an **Event breakpoints** section that breaks on hardware events (see below). Loaded symbol labels (D1) annotate the disassembly (a `label:` line above the matching address) and the breakpoint rows.
- **PPU**: nametable viewer (one of 4 tables at a time; since v3.7.6 also an MMC5 vertical split's own table while a split is enabled, and the picture no longer depends on the dot the emulation stopped on), pattern table viewer (both tables, with palette selector), OAM viewer (sprite list + visual), palette RAM viewer. **v1.5.0 "Lens" Workstream A3** adds a **Scanline trace** tab (the per-scanline scroll/render register-write trace — $2000/$2001/$2005/$2006 — derived from the `debug-hooks` event log, surfacing mid-frame raster splits) and a native **Export CHR to PNG…** button (the combined 256×128 pattern dump) on the Patterns tab.
- **APU**: per-channel scope (waveform), volume meters, register dump. **v3.7.4** adds two read-only sections: **DMC internals** (DB-1: the output unit's shift register in binary with bits remaining and silent / playing, the sample buffer or `empty`, the DAC, the memory reader's current address and bytes remaining, and whether a DMA request is pending, with IRQ enable and loop; from `Nes::dmc_snapshot()`, a `DmcDebugView`) and **Controller ports ($4016 / $4017)** (DB-5: per port the strobe latch, the 4021 shift register in binary with `(shift owed)` when a read has left a clock edge pending, the bit the next read returns, and the held buttons; from `Nes::controller_snapshot`, a `ControllerDebugView`). The ports sit in the same 2A03 register block, which is why they share the window. Both views read `const` getters only (`Controller::peek` does not shift), and `apu_panel`'s tests pin the rows against hand-derived states of planted programs: a 17-byte sample played to its end, the shifter tracking `$FF >> (8 - bits_remaining)` on an all-ones sample, three reads after a strobe, and strobe held high.
- **Memory**: hex viewer of CPU bus + PPU bus, with go-to-address (disabled in RetroAchievements hardcore mode; since v3.4.0 hardcore closes every chip inspector and the Cheats, `TAStudio`, `BasicBot`, latency, atlas, divergence and provenance windows — see "Hardcore mode").
- **Mapper**: identity (mapper id + submapper + name + accuracy tier), ROM/RAM
  sizes with bank counts + battery/NVRAM, the IRQ mechanism (PPU A12 / scanline /
  CPU-cycle) and expansion-audio chip, the live PRG (`$8000-$FFFF`) / CHR
  (`$0000-$1FFF`) bank windows, IRQ-counter state, and the register state log
  (**v1.5.0 "Lens" Workstream I8** deepened this from the bare bank/IRQ dump). The
  cartridge-level metadata is filled by the bus on the read-only `MapperDebugInfo`
  view (output-only; no per-mapper change, byte-identical).

Two additional devtool panels are gated behind the off-by-default
`debug-hooks` feature (the headless test/bench builds omit it and keep a
byte-identical hot path; the hooks are output-only so determinism /
AccuracyCoin are unaffected):

- **Trace** (Debug → Trace Logger): a bounded ring (50k) of each executed
  instruction's CPU register file + cycle, with a live disassembled tail and
  an **export** of the full trace to a text file, which you choose (until v3.8.2 it
  was a fixed name in the system's temporary directory).
- **Events** (Debug → Event Viewer): the frame's CPU register accesses plotted
  on a scanline×dot grid, so you can see *when* in the frame a game touches scroll
  / mapper / APU registers. **v1.5.0 "Lens" Workstream A2** turned this into the
  GeraNES-class **graphical PPU Event Viewer**: a full 341 × 312 per-dot
  read/write **heatmap** (blue = PPU-register read, red = write) with a hover/click
  tooltip (register name + value + scanline + dot) and a synchronized
  register-access table whose selection follows clicks on the heatmap. It captures
  PPU/APU/mapper writes (`$2000-$3FFF` / `$4000-$4017` / `$4020-$FFFF`) **and** PPU
  register reads (`$2000-$3FFF`); each record now carries the accessed byte. Backed
  by the same `debug-hooks` event log (output-only, per-frame reset).

**A recording stops when its window is closed (v3.8.2, S3.5,
`debugger/recordings.rs`).** Until then a window opened once could go on costing
every frame for the rest of the session: Pixel Provenance, Audio Provenance, the
Event Viewer (and the PPU window's Scanline tab, which shares its log), the Trace
Logger, the profiler, the Memory window's heatmap and access counters and the Watch
window's lists all kept their core recording on, and the execution and interrupt
logs the CPU window's call stack uses could not be switched off at all, because the
pump only ever added to them. Now the overlay compares the windows that are open
with what it settled last and switches off what belongs to the ones that closed: at
the end of the egui pass that closed them, or in the pump after the next frame. A
recording two windows share stops with the second. What was gathered stays, and so
do the settings, with two exceptions. The access counters start afresh, because a
byte written while nobody counted would read as uninitialised. Pixel and Audio
Provenance forget what they had: their stores live only while they are armed, and a
write attribution with a gap in it would name the wrong instruction. Two things go on with their window
closed, on purpose: a CPU breakpoint, which stops the game, and the performance log,
which is a file.

The per-frame execution, access and interrupt logs have two owners, the debugger's
windows and a running Lua script. Each used to write the switches for itself, so a
script with no `onExec` switched off the log a Watch breakpoint needed. Each now
writes both needs (`LogNeeds`).

### v1.4.0 Workstream D — symbol loading + event breakpoints

These extend the existing devtools; both are output-only and live behind the
same `debug-hooks` feature (determinism / AccuracyCoin unaffected, feature-off
build byte-identical).

- **Symbol / label files (D1)** — **Debug → Load Symbols (.sym/.mlb/.nl)…**
  (native) picks a label file in one of three formats and merges its
  `address → label` map into the debugger:
  - **`.sym`** — ca65 / WLA-DX `ADDR LABEL` table (bank-prefixed `00:8000`
    addresses keep the low 16 bits; `;` comments and INI `[section]` headers
    are tolerated).
  - **Mesen `.mlb`** — `MemoryType:Address[-End]:Label[:Comment]`; the
    CPU-visible memory types map into CPU space (`G` system RAM → as-is, `R`
    WRAM → `$6000+`, `P` PRG ROM → `$8000+`); a range labels its start.
  - **FCEUX `.nl`** — `$ADDR#Name#Comment` name list (bank banners + comment
    lines skipped).

  Loaded labels annotate the CPU disassembler (a `label:` line above the
  matching address), the breakpoint rows, and the Trace Logger tail / export.
  **Debug → Clear Symbols** drops them. Parsing is a small hand-rolled,
  line-based reader (no new dependency); malformed lines are skipped, never
  fatal. Display-only — the deterministic core is never consulted or mutated.

- **Event breakpoints (D2)** — the CPU panel's **Event breakpoints** section
  arms break-on-event categories: **NMI entry**, **IRQ entry**, **Sprite-0
  hit** (observed where games detect it — a `$2002` read returning bit 6),
  **OAM DMA** (`$4014` write), **DMC DMA** (the sample GET), and
  **PPU/APU/mapper register read/write**. When an armed event fires, emulation
  pauses, the CPU panel opens, and the status bar reports the event kind +
  address + **frame / CPU cycle / scanline / dot**. The taps sit at the same
  observational commit points the event-viewer / interrupt-service / bus-access
  logs already use (`Bus::cpu_read` / `cpu_write` / `notify_irq_service` / the
  DMC GET), record-only — they never perturb emulator-visible state, so the
  determinism contract holds. The default (no category armed) is a single
  `mask == 0` early-out, so the unarmed hot path is unchanged. As with exec
  breakpoints, run-ahead is off while one is armed (v3.8.2), so every frame
  that runs is one that can stop.

- **HD-pack per-pixel inspector (D3)** — **landed in v1.5.0 "Lens" Workstream A4**
  (see below). The v1.4.0 documented deferral is resolved.

### v1.5.0 "Lens" Workstream A — debugger visualization

These finish the GeraNES-class *visualization* devtools; all are output-only and
determinism-neutral (the new core telemetry is `debug-hooks`-gated and off in the
headless / shipped builds, so AccuracyCoin / the determinism oracle are unaffected
and the feature-off build is byte-identical).

- **Input Miniatures overlay (A1)** — **Tools → Input Display** (renamed +
  consolidated in v1.7.0 beta.5 #51; this is now the single "Input Display"
  panel) opens a live panel drawing every connected input device with real-time
  button / axis state: the standard pads (P1..P4, all four with the Four Score)
  and whatever non-standard device occupies the port-2 / expansion slot — Zapper
  (trigger + light-sensor strip), Arkanoid Vaus (paddle-knob slider + button),
  SNES mouse (left/right buttons + motion delta), Power Pad / Family Trainer mat
  (12-button grid), Family BASIC / Subor keyboard (pressed-key count), Konami
  Hyper Shot (P1/P2 Run/Jump), Bandai Hyper Shot (8-sensor mat). The app builds a
  frontend `MiniaturesSnapshot` each frame from the same host-side input state
  the emulator is fed (`input_miniatures_snapshot`) and pushes it via
  `DebuggerOverlay::set_input_display` — no core touch, no determinism surface.

- **Graphical PPU Event Viewer (A2)** — the read/write heatmap described under the
  **Events** panel above (a new `debug-hooks`-gated PPU-register **read** capture
  in the core event log: `EventKind::PpuRead` + a `value` byte on `EventRec`).

- **PPU scanline-trace viewer + CHR→PNG export (A3)** — the **Scanline trace** tab
  plus the CHR→PNG export described under the **PPU** panel above.

- **HD-Pack Builder** (v1.7.0 G5, corrected in v3.8.2) — **Tools → HD Pack → Build HD
  Pack**. It records the distinct tiles the game shows and writes a starter pack
  (`tiles.png` + `hires.txt`). Each visible pixel gives the texel of the tile it
  samples, so scrolled and sprite tiles come out whole; texels that never showed are
  transparent. A CHR-ROM tile is written by its index in the ROM and a CHR-RAM tile
  by its 16 bytes, the two keys the loader has. A redraw with the Builder on takes
  the emulator lock instead of the lock-free picture, and both render branches feed
  it (`App::snapshot_hd_inputs`). A cancelled or failed save keeps the capture.
  The capture belongs to the game it was started in: with another one loaded, or
  none, it waits, can still be saved, and goes on when its own game is back.
  Before v3.8.2 it captured nothing in the default build unless a pack was loaded,
  nor with a tool panel open, and its packs did nothing in CHR-ROM games.
- **HD-pack per-pixel inspector (A4)** — **Tools → HD Pack → Pixel Inspector**
  (native + `hd-pack`). For a chosen NES pixel it shows the HD-pack composition
  trace via a new `HdCompositor::inspect_pixel` query: the dominant tile's CHR
  identity (address / sprite-or-bg / flips / palette) + the Mesen CHR hash, the
  replacement rule that matched (image index) or the gated-off candidate, the
  gating `<condition>` names with their per-frame outcomes (ADR 0014), the base
  (stock) vs final (composited) RGBA, and an original/mod blend slider. The panel
  renders in the app's egui `extra` closure because it needs the live compositor +
  the per-frame snapshots (`present_hd_tiles` / `present_watched_mem` /
  `present_chr_snapshot`) the app captured under the emu lock for `composite`; the
  inspector only reads those already-deterministic snapshots and mutates nothing.
  Since v3.8.2 it stays while a tool panel is open, and reports the tile of the
  pixel itself instead of the one at its 8x8 cell's corner, with `<fallback>` tiles,
  content conditions and `<overscan>` taken into account.

All panels are floating windows in egui's window system. The tool panels
(Cheats / Settings / Netplay / Cheevos / Perf / Input / Input Display /
Replay / TAS / HD Pixel Inspector) are the same windows the menu bar surfaces
directly (see "Chip panels vs tool panels" above).

### v3.8.0 ghost racing (`T-GHOST-RACE`)

`crate::race` (native only) owns the race: `RaceHost` sits in `EmuCore` and is
called at four points of `produce_one_frame`. The player's run is an ordinary
`MovieUi` recording; the ghost is a second `Nes`, stepped and blended into
`present_fb` after the frame's audio is out and its attestation folded. A race
disables run-ahead and rewind. `app/race_ops.rs` acts on the Ghost Race window
(`debugger/race_panel.rs`) and runs the slow parts (rebuilding a challenge's
start, the network, replaying a result) on one worker thread. The online half is
the `race-online` feature. Whatever takes a console or grows with a recording is done
before or after the emulator lock, not under it (v3.8.2): `race::Prepared` makes every
check and builds the ghost, `App::write_battery` writes the save, and only then does
`EmuCore::begin_race` put the player's console at the start; a run that ends is hashed
when it is written. While the race waits for its ghost, each turn gives the audio queue a
frame of silence, so that it does not run dry. User documentation, the ghost-map format and the
platform table: [`ghost-racing.md`](ghost-racing.md).

**Find my character** (v3.8.2, [ADR 0058](adr/0058-the-player-says-which-character-is-theirs.md)).
`race::find::Finder` replays a recording on a `rustynes-find` thread, with one to three
helper threads trying the buttons from states it hands them, each on a console of its
own. It is given the ROM image and an `Arc` of the recording and nothing else, so it
can touch neither the running game nor the emulator lock; dropping it stops it within a
frame's work. `race::search` is the reasoning, with no console in it, and one recording
has one answer whatever the threads do. `app/find_ops.rs` owns the question and the
answer, `debugger/find_view.rs` draws them inside the Ghost Race window, and
`race::store` keeps the answer as a ghost map under its own mark, by which it tells it
from the player's files. The window writes nothing itself: `App::run_after_ui` takes a
"Yes", a "No" or a "That's not me" with the file work the other panels ask for, after the
pass, without the emulator lock and before the game changes, and an answer about a game
that no longer runs is thrown away. Native only, as all of `race` is: the browser build has no
ghost racing and does not offer it.

**Mark my character** (v3.8.2, [ADR 0059](adr/0059-the-player-points-at-their-character.md))
comes to the same kind of map from the player's clicks. Its two pieces of work run as
`race::find::Task`s, on the same kind of thread and as easily dropped: playing the recording
(no button is tried, 120 pictures are kept, about 22 MB), and `race::clicks::solve`, which
works out the rule from a copy of the answers. `race::clicks::Marking` chooses the frames and
holds the answers; `debugger/mark_view.rs` draws the frame and turns a click into a pixel of it.
The picture is the replaying console's own framebuffer, so no display setting takes part.

While a race runs on a map of format 2 that names no camera, the sprite-owner capture is
armed on
the player's console for the scroll of its lines (`race::camera`), and disarmed when the
race ends. It is output-only.

### v1.5.0 "Lens" Workstream C — creator / TAS / speedrun tooling

All frontend-only and additive; replay stays bit-identical (no new determinism
surface).

- **Replay / TAS window (C2)** — **Tools → Replay / TAS** opens a dedicated
  control + read-out surface for the `.rnm` movie machinery (modelled on
  GeraNES's `ReplayWindowUI`), complementing the status-bar HUD. It shows the
  mode (Idle / Recording / Playing) + a frame-progress bar, a **timebase**
  read-out (region + whole-Hz estimate + elapsed / total wall-clock time
  derived from the frame cursor), and a **port-topology** read-out (the device
  on each port — standard pad / Zapper / Vaus / SNES mouse / Power Pad /
  keyboard / Hyper Shot — and whether the Four Score adapter multiplexes
  P1..P4). Controls mirror the F6/F7/F8 shortcuts (Record / Play / Branch /
  Stop) and add **seek-to-frame** (a slider plus Start / −10 / +1 / +10
  buttons) for playback. The app pushes a read-only `ReplayInfo` snapshot each
  frame (`DebuggerOverlay::set_replay_info`, built from the host `[input]`
  config + `Nes::region`); button clicks are drained as a `ReplayRequest`
  (`take_replay_request`) and dispatched under the emu lock
  (`App::handle_replay_request`). **Seek is deterministic**:
  `MovieUi::seek_playback` re-derives state by `seek_to_start` + replaying the
  recorded inputs frame-by-frame — exactly the live replay path — so the
  post-seek framebuffer + cycle are bit-identical to having played to that
  frame (proven by `seek_is_bit_identical_to_linear_playback`).

- **NSF waveform visualizer (C3)** — the **NSF Player** window (Tools → NSF
  Player) gains a per-channel oscilloscope below the track controls: pulse 1/2,
  triangle, noise, and DMC, each a rolling 256-sample strip fed from the
  read-only `Nes::apu_snapshot()` DAC levels once per redraw (the same tap the
  APU debugger scope uses). When the loaded NSF drives an expansion-audio chip
  (`Nes::expansion_audio_chip()` — VRC6 / VRC7 / FME-7 / Namco 163 / MMC5 /
  FDS), the chip name is surfaced and the expansion channels are noted as summed
  into the master mix the standard APU plays. Output-only eye-candy: it samples
  a copy for display and changes no synthesis.

### v1.6.0 "Studio" Workstream C — debugger depth (Mesen2-class)

Frontend-only, built on the existing `debug-hooks` observational logs; replay
stays bit-identical and the feature-off core build is byte-identical. The
keystone is a small expression evaluator (`debugger::expr`) that the rest of the
workstream rides on.

- **Expression evaluator (C1 keystone)** — `debugger::expr::Expr::parse` compiles
  a Mesen-`ExpressionEvaluator`-style string into a reusable AST; `eval` runs it
  against an `EvalContext`. The language supports:
  - **CPU regs** `a x y s p pc`, **PPU** `scanline` / `cycle` (alias `dot`) /
    `frame`.
  - **Memory** `[addr]` (one byte) and `{addr}` (a little-endian 16-bit word),
    both via a non-mutating CPU-bus peek.
  - **Access-context tokens** `value`, `address` (alias `addr`), and
    `isRead` / `isWrite` / `isExec` (case-insensitive) — the access being tested
    during a watchpoint/breakpoint replay; `0` in a context-free evaluation.
  - The full C operator set: `+ - * / % & | ^ ~ << >> && || ! == != < > <= >=`,
    ternary `?:`, and parentheses, on `i64` (comparisons / logicals yield `1`/`0`;
    divide / modulo / shift are guarded so a bad operand can't panic). Number
    literals are decimal, `$hex` / `0xhex`, or `%binary`.

- **Conditional breakpoints + R/W/X watchpoints (C1)** — the
  **Watch / Breakpoints** panel (Debug → Watch / Breakpoints). A **conditional
  breakpoint** is an exec-PC (or address range) plus an optional condition
  expression; it logs a hit when an executed PC is in range and the condition is
  true. A **watchpoint** is an address range + an access class (read / write /
  exec) + an optional condition; it logs every matching access. Hits accumulate
  in a bounded hit log (frame / tag / address / value, symbol-annotated).

- **Watch window + conditional trace (C4, free riders on C1)** — the same panel
  hosts a **watch window** (a list of expressions evaluated against the
  end-of-frame state and displayed each redraw) and a **conditional trace** (a
  format string with `{token}` / `{[addr]}` / `{{addr}}` substitutions, filtered
  by an optional condition expression — both reuse the C1 evaluator).

- **Observational contract (ADR 0010)** — all of the above is **observational**:
  `App::pump_watchpoints` (mirroring the Lua `pump_scripts`) runs after each
  frame, under the emu lock, arms the per-frame exec / access logs the active
  tools need (`Nes::set_exec_logging` / `set_access_logging`), and *replays* the
  just-finished frame's `Nes::exec_log()` / `Nes::accesses()` exactly like the
  Lua `onExec` / `onRead` / `onWrite` hooks. It never intercepts mid-instruction
  or mutates emulator-visible state, so determinism / AccuracyCoin hold. One
  consequence of replay (shared with the Lua hooks): the `value` / `address` /
  `isRead` / `isWrite` / `isExec` tokens are per-access accurate, but the
  register / PPU / `[addr]` tokens reflect the machine's **end-of-frame** state,
  not the exact cycle of the logged access (the panel UI documents this).

- **Hex editor (C2)** — the **Memory** panel (Debug → Memory) is now a full hex
  editor with **CPU bus / PPU bus / OAM** domain tabs. In the CPU domain a byte
  is editable: click it, type a hex value, Enter writes it via `Nes::poke_ram`
  (only `$0000-$1FFF` work RAM is writable — the core exposes no deterministic
  poke for the PPU bus / OAM / ROM, so those domains are read-only). Right-click
  a CPU byte to **freeze** it: the panel emits the frozen address/value as a
  `RawCheat` that the app re-applies after every frame, routed through the SAME
  raw-cheat overlay the Cheats panel uses (see `DebuggerOverlay::enabled_raw_cheats`).
  An **access-type heatmap** toggle tints each CPU byte by whether it was read
  (blue) or written (red) in the last frame, driven by the `debug-hooks` access
  log (refreshed by `App::pump_watchpoints`; arming the heatmap arms the log).
  A **find** box searches the visible domain for a hex byte sequence
  (`DE AD BE EF`) and jumps to the first match at/after the cursor, wrapping
  once. All reads are side-effect-free peeks; the only write path is the
  work-RAM poke/freeze (applied like a cheat), so the no-edit path is
  byte-identical and determinism holds.

  **v3.7.0 (`T-HACK-BPS-RECORDER`): live ROM editing.** Two more domains,
  **PRG-ROM** and **CHR-ROM**, list the cartridge's ROM by offset within that
  section of the image (six hex digits; not a CPU / PPU address) and are
  editable. An edit is not written by the panel: it is queued as
  `DebugPoke::Rom` and applied after the next frame in the gated post-frame
  stage, through `Nes::debug_poke_rom`, which writes the board's own ROM buffer
  in place (the CPU / PPU see the byte from the next access). Its gate,
  `emu::rom_write_refusal`, refuses it under RA hardcore, while a movie records
  or plays or TAStudio is open (read from the movie state, not only from
  `writes_locked`), and
  while `writes_locked` (netplay, TAS replay); a refused write is drained, not
  deferred, and its reason shows in the panel. Each write that lands is fed to
  the session's `PatchRecorder` (`EmuCore::rom_patch`, started from the clean
  image at every ROM load), and **Save patch...** writes its BPS patch and,
  with RAM pins (the enabled raw cheats and freezes), the `.pins.toml`
  sidecar. The button only raises a request
  (`DebuggerOverlay::take_save_patch_request`); `App::save_live_patch` clones
  the recorder under a brief lock after the egui pass, drops the lock, and
  writes the files (desktop only). Boards that do not offer a section (CHR-RAM,
  self-flashing boards, the FFE copiers, FDS, NSF) show why instead of a list.
  Save states carry no ROM, so a rewind keeps an edit and a state loaded on the
  clean image runs the clean ROM. Spec: `docs/live-patch-recorder.md`
  section 5.

- **RAM Search + RAM Watch (C3)** — the **Memory Compare** panel (Debug → Memory
  Compare) is upgraded from the v1.3.0 changed/unchanged search into the
  BizHawk/FCEUX-class tool. **RAM Search** now has an **operator × compare-to
  matrix** — each step keeps candidates whose value satisfies an operator
  (`== != < > <= >=`) against **either** the previous snapshot (find "what went
  down when you lost a life") **or** a typed constant (find "the value that is
  now 99") — plus **sizes** (1-, 2-, or 4-byte little-endian values; changing the
  size resets the in-flight search). Each surviving candidate has **watch** and
  **freeze** buttons. **RAM Watch** is a named list of `(address, size, label)`
  entries with live values, a per-entry **freeze** checkbox (also routed through
  the raw-cheat overlay — a multi-byte freeze expands to one cheat per
  little-endian byte), and native **`.wch` save / load** (a simple
  `addr size label` text format). Read-only against the core (the freeze cheats
  are the only writes, applied post-frame like every other cheat), so the
  no-freeze path is byte-identical.

### v1.7.0 "Forge" Workstream A — editing-capable debugger tools

The inspect-only PPU/OAM panels gain **writeback editors**, and the CPU panel
gains an **inline 6502 assembler**. Every writeback is `debug-hooks`-gated and
routes through the **same gated post-frame poke path** the raw RAM cheats use —
so it is a **no-op under netplay / TAS replay or record / RA-hardcore** and
**byte-identical with the feature off** (the no-edit queue is empty). The chip
stack stays `#![no_std]`; AccuracyCoin holds 139/141 (the two newest upstream PPU tests are known gaps).

- **The gated post-frame poke path.** A new `EmuCore::debug_pokes:
  Vec<DebugPoke>` queue (CPU-RAM / PPU-bus / OAM variants) is drained inside
  `EmuCore::produce_one_frame`, in the *same* caller-side, after-`run_frame`
  stage as the raw cheats, gated by `!writes_locked && !hardcore_blocked`. When
  locked the queue is **cleared, not deferred** (locked = no-op = byte-identical;
  no residual edit can leak into a later unlocked frame). `App` republishes
  `EmuCore::writes_locked` each frame from the EXACT condition `emu.write` uses
  (`netplay || RA-hardcore || movie playing/recording`) and harvests the panels'
  queued edits via `DebuggerOverlay::take_debug_pokes`. The unit test
  `emu::tests::debug_poke_is_gated_by_writes_locked` proves all three gate cases.
- **A1 — tile/CHR + palette + nametable + OAM editors.** An **"Edit (writeback)"**
  toggle on the PPU panel (off by default → read-only) exposes: a **palette**
  editor (click a swatch → edit the 6-bit value, queued as a `$3F00+idx` PPU-bus
  poke), a **nametable** tile/attribute editor (click a 32×30 cell → edit the
  tile byte and the 2-bit attribute quadrant, the latter via a read-modify-write
  of the attribute byte), and a **CHR** byte poker (`$0000-$1FFF`; a no-op on
  CHR-ROM carts, accepted on CHR-RAM). The OAM panel's row list becomes clickable
  to select a sprite, with a Y/tile/attr/X **byte editor**. Core hooks:
  `Nes::debug_poke_ppu` (→ `Bus::debug_poke_ppu`, the structural mirror of
  `debug_peek_ppu`: mapper CHR write / mapper-or-CIRAM nametable / PPU palette)
  and `Nes::poke_oam_byte`, both `debug-hooks`-gated; the PPU-side `debug_poke_*`
  helpers gate on the new `rustynes-ppu/debug-hooks` feature.
- **A2 — iNES / NES 2.0 header editor + read-only "Cartridge Info" pane**
  (native-only, `src/debugger/header_editor.rs`, **Debug → Cartridge Info /
  Header Editor...**). Inspects (read-only by default) and optionally edits the
  16-byte header of a ROM **file on disk** — never the running core. The pane
  shows format / mapper / submapper / mirroring / PRG-CHR sizes / battery /
  trainer / region / console type / RAM and NVRAM sizes (+ Vs. PPU, Vs.
  hardware type and DualSystem for Vs. carts, the extended console type for
  console type 3, and the misc-ROM count and default expansion device of NES 2.0
  headers; all modelled since v2.9.8). The editor exposes combo boxes +
  unit-count fields for every one of them and, on "Write
  header to file", writes the edits over the bytes the file held via the core's
  `serialize_header_preserving` (since v2.9.3; the canonical `serialize_header`
  it used before zeroed every bit `Header` did not model, and was removed at
  v2.9.8) and overwrites the
  file's first 16 bytes (the ROM body is untouched). Decoding reuses
  `parse_header`, so the editor can't drift from the loader.
- **A3 — inline 6502 assembler** (`src/debugger/{cpu_panel,assembler}.rs`). An
  **"Assemble (6502)"** collapsing section (off by default) with an address
  field + a multi-line source box; "Assemble + queue" assembles each line in
  sequence and queues the bytes as `DebugPoke::CpuRam` writes (work RAM
  `$0000-$1FFF` only — the same gated target as the raw cheats; writes elsewhere
  are core no-ops). The opcode-encoding table is **derived at runtime from the
  canonical disassembler** (`rustynes_cpu::disassemble_at`), so it can never
  drift from the CPU core's decode. Branch displacements are range-checked.

### v1.7.0 "Forge" Workstream C — debugger depth (source-level / step / callstack)

Frontend-only, output-only telemetry built on the SAME `debug-hooks`
observational per-frame log-replay model as the v1.6.0 Watch panel: it is folded
in `App::pump_watchpoints` (under the emu lock, after each frame) and only
*reads* the just-finished frame's `Nes::exec_log()` / `Nes::accesses()` /
`Nes::interrupt_log()` (plus side-effect-free `Nes::cpu_bus_peek`). It never
intercepts mid-instruction or mutates emulator-visible state, so determinism /
AccuracyCoin hold, and with the core's `debug-hooks` feature OFF (the headless
test / bench builds) the build is byte-identical. None of these are v2.0 items —
they ride the current PPU-dot scheduler.

- **Call stack + step verbs (C1)** — `debugger::callstack::CallstackTracker`
  rebuilds a Mesen2-`CallstackManager`-class live 6502 call stack each frame by
  walking the exec log: `JSR` (`$20`) pushes a frame (return = `pc + 3`, target =
  the next executed PC), `RTS` (`$60`) / `RTI` (`$40`) pop, and a non-sequential
  PC transition the previous opcode does not explain (not a branch / `JMP` /
  call / return) is correlated against the per-frame interrupt-service log to
  label it an **NMI** or **IRQ/BRK** frame. The CPU panel grows a **Call stack**
  section listing the frames (innermost first, symbol-annotated) plus the
  stepping verbs **step-over / step-out / run-to-NMI / run-to-IRQ /
  step-scanline / step-frame**. A clicked verb is queued on the tracker;
  `App::pump_watchpoints` keeps the (paused) emulator advancing frame-by-frame
  until the verb is satisfied (`CallstackTracker::take_satisfied`), then pauses
  and opens the CPU panel — exactly like a breakpoint hit. The tracker is dropped
  on reset / power-cycle (`DebuggerOverlay::reset_debug_telemetry`).
  Its opcode-length and control-flow table moved to `rustynes_core::callflow`
  in v3.7.4 (DB-3), shared with the guest profiler; its behaviour is
  unchanged. Two limits of the PC-only model, recorded rather than fixed there
  (the profiler below avoids both by reading `S`): an IRQ or NMI that lands
  just before a `JSR`, branch or `RTS` is read as that instruction, and a
  `BRK` consumes an interrupt-log record without pushing a frame, so the next
  hardware interrupt takes the `BRK`'s label and the `BRK` handler's `RTI`
  pops the caller's frame.

- **Guest profiler (v3.7.4 DB-3, `guest-profiler` feature, default off).** A
  **Profiler** section under the CPU panel's call stack: Start / Restart /
  Stop, the last frame's cycles, attributed cycles and instructions, and the
  top 16 entries (kind, address, symbol, calls, exclusive and inclusive CPU
  cycles). The tracker owns a `rustynes_core::profiler::GuestProfiler`, fed
  by the same per-frame pump as the call stack; a running profile keeps that
  pump alive (`wants_emu_pump`), keeps the core's instruction trace ring on
  (it is the profiler's input, so the Trace panel shows records while a
  profile runs), and restarts from zero on a timeline jump (reset, state load,
  rewind). The profiler reads the ring after each frame and adds nothing to
  the run loop. Part of `full`. Two limits: Stop restores the ring to its
  state at Start, so toggling the Trace panel while a profile runs can leave
  the ring on or off against the panel's wish until it is toggled again; and
  the frame that completes a timeline jump is not attributed (the restart
  happens at that frame's pump).

- **Memory access counter + uninitialized-read detection (C2)** —
  `debugger::access_counter::MemoryAccessCounter` is a Mesen2-`MemoryAccessCounter`-class
  per-address (`$0000-$FFFF`) side-array of read / write / exec counts + a
  last-access CPU-cycle stamp + a sticky **`UninitRead`** flag (set when a
  volatile-RAM address — `$0000-$1FFF` work RAM or `$6000-$7FFF` cartridge WRAM —
  is read before it has ever been written). Reads / writes come from the access
  log, executes from the exec log. The Memory panel grows an **Access counters**
  section (toggle to enable — it arms the access + exec logs; a Reset button; the
  in-view 16 addresses' R/W/X counts + an `uninit` marker). Output-only.

- **ca65/cc65 `.dbg` source-line mapping (C3)** —
  `debugger::source_map::SourceMap::load_dbg` parses the ld65 `--dbgfile` `.dbg`
  format: it gathers the `seg` (CPU base address), `span` (segment + offset +
  size), and `file` tables, then resolves every `line` record's `+`-joined span
  list to CPU addresses, building an `address -> (source file, line)` map. The
  CPU panel disassembly is annotated with the original source line (a
  `; file:line` comment line above the matching instruction), complementing the
  v1.4.0 `.sym`/`.mlb`/`.nl` symbol-name labels. Loaded via the existing
  **Debug → Load Symbols** picker (the filter + extension dispatch now also
  accept `.dbg`, routing to `DebuggerOverlay::load_source_map`). Display-only;
  the parser tolerates malformed / future-extended lines without aborting.

### v1.7.0 "Forge" Workstream D — timeline + scaling rewind engine

Two additive, output-only / determinism-neutral pieces that scale the
session-history machinery: a scrubbable full-session **HistoryViewer** with
clip export (D1, frontend), and a **Zwinder-class compressed greenzone** that
the TAStudio editor now stores its save-states through (D2, core-adjacent). Both
ride the current PPU-dot scheduler — **no timebase change** — so AccuracyCoin
(139/141; the two newest upstream PPU tests are known gaps) holds and the shipped / native / `no_std` / wasm builds stay
byte-identical (the HistoryViewer only *observes*; compression is lossless).

- **HistoryViewer (D1)** — `src/history_viewer.rs`. A bookkeeping layer over the
  per-frame rewind ring that records the live session's **input stream**
  (`FrameInput` per port) in lock-step with the emulator + periodically stashes
  a **start-anchor** save-state, on every session and not only once a window asks:
  the export is for time that has passed. Since v3.8.2 an anchor leaves out the
  thumbnail and reuses an evicted anchor's memory. It is driven from
  `EmuCore::produce_one_frame` on persistent forward frames only (never on a
  rewind step), *after* the `nes` borrow is released — it reads the
  already-latched inputs + copies an already-produced save-state, so it cannot
  perturb emulation. **Tools → Export Last 30s (.rnm)** assembles a
  `rustynes_core::Movie` covering the trailing N seconds (start = the nearest
  anchor at-or-before the window, input stream = the recorded frames forward)
  and writes a `.rnm` via the save dialog; the clip **replays bit-identically**
  through `MoviePlayer` (unit-tested in the module). Frame ordering / eviction /
  export key off a monotonic internal record index, not the emulator's
  `frame()` (which repeats once at boot), so the timeline is robust. Cleared on
  ROM load + power-cycle. Native + `wasm-winit`.

- **Zwinder-class compressed greenzone (D2)** — `rustynes_core::zwinder`
  (`ZwinderStateManager`, `#![no_std]` + `alloc`). The compressed successor to
  the v1.6.0 uncompressed greenzone: frame-keyed snapshots stored as **LZ4 XOR-
  deltas** against periodic keyframes (interval default 16), with **reserved
  anchors** (frame 0 + markers + branch points, always self-contained keyframes,
  never evicted) and **density-tiered eviction** over the *compressed* sizes
  (thin the dense, distant-from-cursor past first; keep the cursor neighbourhood
  dense). Source: BizHawk `ZwinderBuffer` / `ZwinderStateManager`. The TAStudio
  greenzone (`src/tastudio/greenzone.rs`) is now a thin `usize`-frame adapter
  over it, so the same RAM holds far more history (feature-length TASes) and the
  deterministic seek/replay contract is unchanged — the TAStudio suite + the
  greenzone adapter tests still pass. **Determinism gate:** compression is
  lossless — `restore(compress(store(s))) == s` byte-for-byte; proven by the
  in-module `round_trip_equality_lossless` test (keyframes + deltas + post-
  eviction) **and** the integration tests in `rustynes-test-harness` that drive
  real `Nes` snapshots through store → compress → decompress → restore and
  assert byte-equality. LZ4 (`lz4_flex`, already a core dep + no_std-wired) is
  reused as the deflate codec; the round-trip gate is codec-agnostic.

<a id="v380--the-branch-tree"></a>

#### v3.8.0 — the branch tree

`T-TAS-BRANCH-TREE`. `TAStudio`'s branches form a tree: each knows the branch it
was forked from, and any two timelines can be compared and merged
(`src/tastudio/branches.rs`; the Lua calls are in
[scripting.md](scripting.md#tastudio--control-the-piano-roll-editor-b1)).

- **The current branch** is the last one created, saved or loaded. A new branch
  is its child. Deleting a branch moves its children up to its parent, so a
  delete never takes another branch with it.
- **Save** overwrites a branch with the working timeline (input, markers, cursor
  and console state) and keeps its place and its text.
- **Diff** lists the runs of frames whose input differs. Whole frames are
  compared: four controllers, the expansion byte and the non-controller input.
  Frames only the longer timeline has are differences, blank or not.
- **Merge** copies a range of input frames from one timeline into another,
  replacing each frame whole. A range past the source's end is cut there; a
  target that ends sooner is extended with blank frames. Markers are not merged.
  Merging into the working timeline is an ordinary input edit and counts
  re-records. Merging into a branch before the frame its save-state was taken at
  drops that state, and loading the branch then replays its input from power-on.
- **The panel** indents the branches as a tree, underlines the current one, and
  numbers them from 1 as Lua does. *Diff* compares a branch with the working
  timeline; a click on a run selects it for *Merge*, which copies it from the
  branch into the working timeline, as far as the branch goes; a run past its end
  cannot be selected. The compare closes when a delete or another project
  renumbers the branches. A name is applied once, when its field is left or the
  panel is closed, and before anything the same click asks for, a save included.
- **The project file** (`.rnmproj`) is version 3: each branch adds its parent and
  text, and the file ends with the current branch. Versions 1 and 2 still load,
  with every branch a root. A parent must come before its child, so a file
  cannot describe a cycle, and texts are charged to the 1 GiB decode budget.
- **A script cannot outgrow the loader.** `tastudio/cost.rs` counts a live
  project exactly as the load's pre-pass counts a file, and every script command
  that would pass the budget is refused before it changes anything.

#### v2.1.10 "Creator Tools" (B8) — force-greenzone

The normal greenzone keeps a density-tiered *skeleton* (keyframe stride + a dense
cursor neighbourhood), so scrubbing to an arbitrary frame costs a
load-nearest-keyframe + short re-emulate. **Force-greenzone** lets the user pin a
bounded frame range where a save-state is guaranteed at *every* frame, so
scrubbing / rewinding anywhere inside it is instant — for tightening a boss
pattern or a hard movement puzzle frame-by-frame.

- **API:** `TasEditor::set_forced_greenzone_range(Some((start, end)))` /
  `forced_greenzone_range()`; toggled from the piano-roll header's **"Force GZ"**
  checkbox (`TasRequest::SetForcedGreenzone`, dispatched under the emu lock). The
  checkbox forces a window of up to `MAX_FORCED_GREENZONE_FRAMES` ending at the
  cursor.
- **Mechanism (`src/tastudio/greenzone.rs`):** `Greenzone` tracks a normalised,
  span-clamped forced range plus the set of frames it *itself* pinned as anchors.
  `store()` pins a forced frame as a non-evictable anchor (so budget eviction
  never drops it); the `seek` / `record_frame` capture loops now store at every
  forced frame, not just the keyframe stride. Shrinking / clearing the range
  releases **only** the anchors force-greenzone added — a marker / branch-point
  anchor the editor pinned for its own reasons is untouched.
- **Memory budget:** the span is clamped to `MAX_FORCED_GREENZONE_FRAMES`
  (10,800 ≈ 3 min at 60 fps). Because forced frames escape density-tiered
  eviction, an unbounded range would defeat the byte budget — hence the cap. At
  the desktop save-state cost (≤ 1 ms to capture, ≤ 64 KiB uncompressed, far less
  under the Zwinder XOR-delta + LZ4 codec) the worst-case pinned footprint is on
  the order of tens of MiB compressed, well inside `DEFAULT_GREENZONE_BUDGET`
  (256 MiB).
- **Determinism:** force-greenzone is a pure *caching* optimisation. A seek into
  the forced range is bit-identical to a linear replay (the
  `force_greenzone_caches_every_frame_and_stays_bit_identical` editor test), so
  the TAS / save-state contract is unchanged.

### v1.6.0 "Studio" Workstream G — A/V recording (`av_record`, native + `av-record` feature)

A recording's sound is always as long as its picture (v3.8.2). Fast-forward and a
machine without an audio device record the sound they do not play, a rewind step
records its picture with one frame of silence, and a frame that a breakpoint splits
is recorded once. Before, those pictures went in without sound, and everything after
them was heard that much too early.

Records the running game to a `.mp4` / `.mkv` (video + synchronized audio), and
since v2.1.9 to an animated `.gif` (video-only) or a `.wav` (audio-only).
**Native-only + behind the default-OFF `av-record` feature**, so the shipped /
wasm / `no_std` builds are byte-identical with it off (the module is not even
compiled). Implemented in `src/av_record.rs`.

- **Output format = the chosen extension (v2.1.9).** The recorder captures the raw
  streams the format holds to temp files (v3.8.3: only those; a `.wav` used to write
  14.7 MB of picture a second for nothing, and a `.gif` its sound); the file extension
  picked in the save dialog (`Container::from_path`) selects them. `.mp4` / `.mkv` = the two-input A/V mux (unchanged); `.gif` =
  video-only through the single-pass `palettegen` / `paletteuse` filtergraph
  (per-clip optimized palette + Bayer dither, decimated to 25 fps for a small
  crisp GIF); `.wav` = audio-only transcode of the mono `f32le` PCM to canonical
  16-bit PCM. The arg builders (`ffmpeg_args` → `gif_args` / `wav_args`) are pure
  and unit-tested.
- **A/V sync offset (v3.5.0, `FE-03`).** Settings → Recording → *A/V sync
  offset*, `-1000..=1000` ms, persisted as `recording.audio_offset_ms`
  (`#[serde(default)]` = 0). It is applied once, at the stop-time mux, to the
  `.mp4` / `.mkv` audio track: positive adds the output filter `adelay=<ms>`
  (the sound comes later), negative puts `-ss <seconds>` on the audio input
  (its first `|ms|` is dropped, so the sound comes earlier), and `0` adds no
  argument at all, so the default mux is unchanged (the whole argument vector is
  pinned by `a_zero_sync_offset_leaves_the_mux_arguments_unchanged`). The
  capture needs no correction (each frame's audio is the audio produced for
  that frame); the offset is for latency a TV, capture chain or editor adds
  on playback. GIF and WAV ignore it. `the_sync_offset_moves_the_audio_in_a_real_encode`
  encodes a click at 0.5 s with offsets 0 / +120 / -120 ms through the real
  `ffmpeg`, decodes the track back and requires the click to move by the
  offset within 3 ms (measured 2026-10-20, ffmpeg n9.0.2: 500.40 / 620.27 /
  380.27 ms); it returns early, saying so, where `ffmpeg` is absent, as in the
  CI images.

- **Capture is a read-only tap on the already-produced output.** Inside
  `EmuCore::produce_one_frame`, *after* the emulator has produced the frame, the
  recorder copies the visible framebuffer (`present_fb`, RGBA8 256x240 — the same
  source the screenshot path reads) and the same audio samples the audio sink
  received that frame (`audio_buf[..n]`, mono `f32`). It **never** advances the
  emulator, mutates the core, or alters the per-frame framebuffer / audio, so the
  **determinism contract is untouched**. With
  the feature off the produce path is byte-identical.
- **Encoder = external `ffmpeg`, once, at the end.** While recording, **rawvideo**
  (`rgba`, 256x240, at the region frame rate as an exact rational
  `1e9 / frame_nanos`) and **mono `f32le`** PCM go to two capture files beside the
  output. Stopping closes them and runs `ffmpeg` over both on a thread of its own, into
  a staged file that is renamed over the chosen name when it is whole. The default
  output is H.264 (`libx264`, `veryfast`, `yuv420p`) + AAC. This keeps the default build
  free of heavy media codecs: the only dependency is the system `ffmpeg` binary at run
  time.
- **A take's files are its own (v3.8.3).** The captures and the staged file carry the
  process number, a count and the time in their names
  (`<out>.<take>.video.rustynes-avtmp`), and are created exclusively, so two copies of
  the program recording to one name do not empty or delete each other's, and nothing is
  written through a link that was there before. The last one to finish has the name.
- **A recording that ends early is kept (v3.8.3).** When a write fails (a full disk), when
  the game is closed or another is opened, and on Quit, what was captured is cut to whole
  frames and encoded, and the status line says how far it goes. If the encode itself
  fails, the captures stay and the message names them with their format. Before, all of
  these deleted the take; only the full disk left a line, on stderr.
- **Graceful fallback when `ffmpeg` is absent.** Arming fails with a clear toast
  (`A/V recording unavailable (no ffmpeg?)`) and emulation continues untouched.
- **Menu wiring.** Tools → **Record A/V** toggles via `MenuAction::AvRecordToggle`
  dispatched *after* the egui pass (like the other tools). Start opens an rfd
  save dialog (default `<data_dir>/recordings/<rom>-<utc>.mp4`); a second click
  stops + finalizes. The menu label flips to "Stop A/V Recording" while armed.
  wasm has no menu item (the variant stays un-gated so the match is exhaustive).
- **Carryover (maintainer manual-verify):** actual encoded-file playback can't be
  headless-verified (no GPU / no codec exercise in CI), like the egui-render
  carveouts — the unit-testable parts (ffmpeg arg construction, container
  inference, frame/audio buffering bounds, start/stop state) are covered by
  `av_record`'s tests. The FCEUX-style Code/Data Logger (output-only PRG/CHR
  coverage side-array) is **deferred** (not in this cut).

### v1.7.0 "Forge" Workstream H8 — spectator netplay (read-only)

The Netplay panel gains a **Spectate (watch, read-only)** control next to
Host / Join. It dials a host and runs a `rustynes_netplay::SpectatorSession`
(`netplay_ui::NetplayUi::start_spectate`): the local emulator replays the
match's *confirmed* input stream, one frame at a time, and **sends no gameplay
input**, so your controls do nothing and you cannot perturb the match. Because a
spectator predicts nothing and rolls back never, its framebuffer is
byte-identical to the players' confirmed timeline (unit-tested). It runs behind
the live match by the network latency; the status bar shows `NET spectate fN
+pending` (`pending` = confirmed-but-unshown frames). The host-side
broadcast/relay is a documented maintainer-manual carryover — see
`docs/netplay-webrtc.md` §4. So a direct Spectate needs a broadcaster that forwards the
match; the panel says so, and points to the relay, which RustyNES hosts can publish to.
Since v3.8.3 nothing of the player's game is touched until there is a match to show: the
cold boot comes with the first of it (`NetplayUi::take_console_to_watch`), for the relay
as well. After 15 seconds without any, or 20 without anything new, the session ends with
the reason. A relay that closes the connection is reported once the frames it sent before
have been shown.

Since v2.9.9 (NF-15) a spectator shows nothing until it has seen a player's
`Sync` with its own identity (same ROM, same machine configuration); inputs
arriving first are buffered. A `Sync` for another ROM or configuration ends the
session with the reason, as the player handshake does. Before, a mismatched
spectator ran the stream anyway and showed a different game. A relay that fans
the match out to spectators must therefore forward a `Sync`, as it forwards
`Roster`.

### v1.7.0 "Forge" Workstream H9 — power-user niceties

All additive + frontend-only; the core stays byte-identical.

- **Game Genie encoder** (Cheats panel, "Game Genie encoder" section) — enter a
  PRG address (`$8000-$FFFF`), a data byte, and an optional compare byte, click
  **Encode** to get the canonical 6-/8-character code, then **Add to list**.
  The encoder (`genie_encode`) is the exact inverse of the core decoder; every
  code it emits round-trips back through `rustynes_core::GenieCode::new` to the
  same substitution.
- **`.tbl` text tables** (`genie_encode::Table`) — parse the community
  `XX=glyph` byte→glyph table format and render a byte stream into readable text
  (for games with a non-ASCII character encoding, in the hex editor / RAM
  search).
- **Movie subtitles → `.srt`** (File → Movies → "Export subtitles (.srt)") —
  export the open TAStudio movie's named markers as a frame-exact SubRip
  subtitle track at the region's frame rate (NTSC's 60.0988 fps stays
  drift-free), for muxing into an A/V dump (`movie_srt::markers_to_srt`).

**Detached tool windows (v2.3.0 "Datum II").** Every tool panel can be detached
into its **own real OS window** (`crates/rustynes-frontend/src/detached.rs`) —
the fix for the Windows-10 "every tool window is trapped inside the main window"
report. RustyNES does not use egui's native multi-viewport path: each detached
window owns its own `egui::Context`, `egui_winit::State`, `egui_wgpu::Renderer`
and `wgpu::Surface`, shares the main `Gfx`'s one instance / adapter / device /
queue, and is rendered on its own `RedrawRequested`, where the panel's borrows
(`&mut Nes`, panel state) are re-acquired by re-running the panel dispatch under a
thread-local render-target filter (`DebuggerOverlay::render_detached_body`).
Nothing is stashed across frames, so no `unsafe` and no lifetime erasure are
needed; the module's preamble gives the full reasoning. Native-only: wasm is
single-canvas and keeps every tool panel docked as an `egui::Window`.

*History:* the detach affordance first shipped in **v2.2.9 "Studio II"** as the
shared `detachable_window` helper (`debugger/mod.rs`), which popped any of 18 tool
panels out via `ctx.show_viewport_immediate` with a Reattach affordance and its
prior first-open geometry (a `WindowCfg`). Because the frontend was then a
single-viewport `egui_winit` integration (`embed_viewports` left at its default
`true`), that rendered the panel **embedded in the main window** rather than in a
separate OS window; v2.3.0's `detached.rs` replaced that embedding (the
`detachable_window` helper itself remains in `debugger/mod.rs`).

**Deferred (noted for a follow-up):** Virtual Pad (clickable on-screen
controller → `SharedInput`), input Macros feeding the piano-roll pattern-paint,
BasicBot (savestate-anchored brute-force search), A/V dump codec/sync depth,
FDS Firmware Manager (BIOS hash-verify), Multi-Disk Bundler (shipped v3.5.0,
`FE-04`; below), and a first-class
headless Batch Runner. The shipped subset (spectator + Genie encoder + `.tbl` + `.srt`) is the
self-contained, fully-tested core; the deferred items are larger and more
cross-cutting (most touch `app.rs`/the emu thread heavily, which a parallel-merge
cut keeps minimal).

### Multi-Disk Bundler (v3.5.0, `FE-04`)

`bundle.rs` (native-only). A `.rnbundle` TOML manifest names image slots
(`[[slot]] name / path`, paths relative to the manifest, names defaulting to
the file stem); every slot must be the same kind, by extension:

- **FDS bundle** — `merge_fds` parses each slot with the core's `parse_fds` (so
  fwNES, headerless and QD dumps are all accepted, as a single `.fds` load
  accepts them) and concatenates the sides, in slot order, into one headerless
  image; that image loads exactly as a `.fds` does (`build_fds_nes`, the BIOS,
  the `.fds.sav` keyed by the merged image's pristine hash, which is stable for
  a given manifest and images). Each side gets a name, `"<slot> side A"`, ...,
  which the Famicom Disk System submenu shows instead of "Side N"
  (`ShellFrame::disk_side_names`). More than 255 sides together is refused.
- **Cartridge bundle** — slot `i`'s image is the ROM (`read_rom_or_bundle(path,
  i)`, clamped); Emulation → Multicart (`ShellFrame::bundle_slots`,
  `MenuAction::SelectBundleSlot`) reloads through the manifest with another
  slot. Each slot is an ordinary ROM load (its own saves, cheats, overlay).

`read_rom_or_bundle` replaces the `std::fs::read` of both ROM load paths
(`load_rom_at`, behind `load_rom_from_path`, and the command line's
`load_startup_rom`), so a bundle opens from the menu, Open Recent, a drop and
argv alike; any other file reads as itself, unchanged. `App::bundle` holds the
open bundle and every non-bundle load clears it. File → New Multi-Disk Bundle…
(`new_bundle_dialog`) picks the images, then the manifest path, writes the
manifest atomically (`manifest_text_for`: relative paths when the images sit
under the manifest's directory) and opens it. Reads are bounded (manifest
64 KiB, each image 16 MiB, at most 64 slots).

Tests: eight in `bundle.rs` — manifest resolution and refusals (no slots, too
many, mixed kinds, an unsupported image, bad TOML), the merge's side order and
names, a bad disk and the 255-side bound, both kinds opened from real files, a
written manifest round-tripping, and the merged set building a three-side
console (`Nes::from_disk`, an 8 KiB zero image standing in for the BIOS).
**Manual:** the dialogs and menus, and a real multi-disk game booting from a
bundle with its BIOS.

### Game Genie code database + per-game nomination (v1.8.9 / v2.1.3)

The Cheats panel does not only *decode* a code you type — it **nominates** the
known Game Genie codes for the loaded ROM. When a game is recognized, a
category-grouped pick-list ("Known codes for …") appears above the manual entry
box; each row feeds the SAME validated path as a typed code
(`add_code_by_str` → `rustynes_core::GenieCode::new` → the cheat persistence /
post-frame poke overlay), so nominated and hand-entered codes are
indistinguishable downstream. The pick-list is **frontend-only** (`genie_db`) —
it never touches the deterministic core, and a malformed catalog row is silently
dropped at load, so the determinism / no-cheat firewall is untouched.

Recognition is by **CRC32**, computed for a loaded ROM in two conventions — the
header-**excluded** `game_db::rom_crc32` (CRC of PRG-ROM + CHR-ROM) and the
full-file **No-Intro** `game_db::rom_crc32_full` (CRC of the whole `.nes`
including the 16-byte iNES header). The debugger stashes both at load
(`set_rom_crc` / `set_rom_crc_full`) and the panel unions matches across three
bundled catalogs, de-duplicated by code (`codes_for_crcs`):

- `genie_database.tsv` — the small curated starter set;
- `genie_database_full.tsv` — the **bulk catalog** (~10.8k codes across ~520
  USA/World games), ingested from libretro-database's Game Genie files
  (CC BY-SA 4.0, credited in `NOTICE`) and keyed by the **full-file** No-Intro CRC (multiple CRCs per game
  cover the dump revisions); and
- `genie_database_headerless.tsv` — the **header-excluded re-key**: the same
  ~10.8k bulk codes re-keyed to `rom_crc32` (via the NES 2.0 database's content
  CRCs, joined by game name; ~16.5k rows over 521 games).

The third catalog is what makes matching **header-insensitive for every game**:
the full-file key only matches a dump whose header is byte-identical to
No-Intro's, but a **re-headered** dump (common — different tools rewrite the iNES
header) has the same PRG + CHR content, so its header-excluded `rom_crc32` still
resolves. It is regenerated by `scripts/gg/gen_headerless_genie_db.py` (the NES
2.0 database `nes20db.xml` is a build-time input, never committed). All three
catalogs ship on **every target including the wasm browser demo** — together they
gzip to ~370 KiB, inside the wasm bundle's 5 MiB size budget (the bundle is
~3.96 MiB gzip, ~1 MiB headroom). Codes, effect names, and the No-Intro / NES 2.0
CRC32s are factual data (not Nintendo program code) and freely redistributable;
commercial ROMs are, as always, never committed.

## v3.x features, from the player's side

Short entry points; each links to the page that specifies it.

### Ghost racing and challenges

Tools, Ghost Race (desktop only). Record a run and race it, race a `.rnm` someone
sent, start a same-seed challenge from a seed or from where you are, and, once
online challenges are on, today's challenge, shared races and result boards whose
times stay unverified until **Check** replays them on your copy. The implementation
note is under [v3.8.0 ghost racing](#v380-ghost-racing-t-ghost-race); use, **Find my
character** for a game with no ghost map, the ghost-map format and what is checked are in [`ghost-racing.md`](ghost-racing.md).

### Netplay and watching, from the player's side

Desktop, Tools, Netplay: host or join by address and port over UDP, two to four
players, or **Spectate (watch, read-only)**, directly or through the hosted relay by
its match id. A host can publish its matches to the relay
(`[netplay] edge_publish`), and anyone with the match id can watch: the viewer
gets the inputs and runs its own emulator. The browser build has its own
**Netplay (browser)** window that hosts or joins through the hosted lobby by
room code, over WebRTC with TURN when a direct path fails; the Android and iOS
apps join by room code too. A session refuses a peer of
another emulation epoch or with other hardware options, with the reason. A request that
cannot be carried out (no game, an address that is none, no relay set up) says why on the
status line, and a field that will not do is named below it (v3.8.3).

Netplay has the console to itself (v3.8.3). The session gives it the players' pads; the
microphone key, a mouse, light gun, mat or keyboard, and changes of the console's settings
(Four Score, DIP switches, Port-2 device, console model, PPU revision, OAM decay) reached one side only
and parted the peers. The devices rest while a session runs, and the settings are applied when
it is left. Every way out of a session is one function, `App::end_netplay`: the Leave
button, a save that cannot be written, closing the game, opening another (by the menu, a key
or a dropped file), and the end of the program. A session that has failed still has the
console until then, and one that takes another's place takes it over. A game that was paused goes on when a session is asked for, and is paused
again if none comes of it. Design:
[`netplay-webrtc.md`](netplay-webrtc.md), [`netplay-session.md`](netplay-session.md);
settings: [`user-guide/configuration.md`](user-guide/configuration.md).

### "Saving is off: load the game again"

A movie, TAStudio, a race and netplay run the game on save memory that is not the
player's, so nothing is written to the player's save while they run and after
they end, until the game is loaded again; `EmuCore::saving_is_off` holds that whole
time and the status bar says so (v3.8.0, desktop and browser). Before a session
starts, the player's save is written; on the desktop a session is refused, with
the reason, when that write fails.

**Saving comes back at the first start from nothing** (v3.8.2): a Power Cycle, as
well as a load, once no movie, race, TAStudio project or netplay session has the
console (`EmuCore::power_cycle_console`; `web_power_cycle_console` in the browser,
which reads its record again). It cannot come back sooner. When a movie ends the
game runs on in the movie's progress, which is in its work RAM as well as in its
save RAM; with the player's file bound again, the game's next save would write that
progress over the player's own. A Reset leaves work RAM alone, so it is no way back
either. The power cycle puts back the save RAM, or the FDS disk, from before the
session (`EmuCore::before_session`, taken as each session begins and handed to
`release_battery_for_session`, so an attempt that was refused leaves nothing behind;
netplay takes it inside the tick that powers the console on,
`NetplayUi::take_before_session`, and not while it still connects),
and empties the rewind buffer, since a step back would lead into the
session. What it does not guard against, and a load never did either, is a save state
made during the session and loaded afterwards: it carries the session's save RAM.

### TAStudio's branch tree (v3.8.0)

Branches remember the branch they were forked from and can be named. The panel
compares two timelines frame by frame and copies a range of input from one into
another; Lua does the same through `tastudio:addbranch`, `savebranch`,
`removebranch`, `diffbranches`, `mergebranch` and `getcurrentbranch`
([`scripting.md`](scripting.md)). Projects are `.rnmproj` version 3.

### Command-line tools, and the editor and agent entry points

The `rustynes` binary also runs headless tools (native only): `rustynes hazards`
([`hazards.md`](hazards.md)), `rustynes test-rom` and its GitHub Action
([`homebrew-ci.md`](homebrew-ci.md)), `dump-check`, `stems`, `nsf-rip` and
`patch-regress` (`rustynes help <topic>` lists them). Two separate binaries serve
editors and agents: `rustynes-mcp`, a Model Context Protocol server
([`mcp-server.md`](mcp-server.md)), and `rustynes-dap`, a Debug Adapter Protocol
debugger with a GDB stub ([`dap-debugger.md`](dap-debugger.md)).

### RetroAchievements in the browser

Built only with the `browser-cheevos` feature, which is off by default and not in
the hosted build: casual mode only, through the hosted service's allowlisted
proxy, which stays switched off until RetroAchievements answers the integration
request. Desktop RetroAchievements, hardcore included, is below; the browser
design is in [`cheevos-browser.md`](cheevos-browser.md).

## The browser build

One thread: WebAssembly runs the emulator, egui and wgpu on the page's main
thread, a frame per `requestAnimationFrame` (`pace_and_produce_wasm`), so the
`EmuHandle` lock never contends. Saves live in `IndexedDB`
([Battery saves in the browser](#battery-saves-in-the-browser-indexeddb-wasm-winit-v297)),
and since v3.8.0 a movie, TAStudio or netplay leaves the player's save alone. The
service worker (`web/sw.js`) makes the page installable and playable offline, and
since v3.8.0 a visit runs the current version:

<!-- Diagram source: images/frontend/browser-build.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/frontend/browser-build-dark.svg"><img src="images/frontend/browser-build-light.svg" alt="Sequence between the browser, the service worker and the server: the browser opens the page; the worker fetches it with no-cache and meanwhile looks up the last complete version in its cache. With no complete version cached yet, the worker waits for the server however long it takes and passes the page on (offline: an error). With one cached: if the server answers within 3 s, the current page goes to the browser and the worker caches that version once all its files are in; offline, on an error or after more than 3 s, the browser gets the stored page, and a late answer is kept ready for the next visit"></picture>

![Wireframe of the browser build: the page's ROM and FDS BIOS pickers around the canvas, which draws the same egui menu bar and status bar (with the amber "Saving is off: load the game again" notice), the touch controls and Power Pad, the Lua panel and the share link; beside it, the Netplay (browser) window with its signalling server, room code and roles, and the list of what the browser build has and leaves out](images/frontend/web-layout.png)

The content-named `.js` and `.wasm` are served from the cache first; files whose
names do not change (icons, manifest, handbook) are left to the browser. Details
under [Web / wasm parity](#web--wasm-parity-v170-forge-workstream-h6).

## The other frontends

The same core runs under the Android and iOS apps and the libretro core, and the
MiSTer core is checked against it. Each wireframe was drawn as SVG by the agy CLI
from a fact sheet of the labels as the code has them (`images/frontend/src/`);
the game area is an empty placeholder. Their own pages carry the detail:
[`android.md`](android.md), [`ios.md`](ios.md), [`mister.md`](mister.md) and the
[libretro core's docs](libretro/architecture.md).

![Wireframe of the Android app: one emulator screen that switches layout on window width (below and above 840 dp), the library with search, filters and sort, the game area with the on-screen controller and the control bar's 17 entries, and the bottom sheets for settings, save states, Game Genie codes, controllers and netplay (LAN or online by room code)](images/frontend/android-layout.png)

![Wireframe of the iOS app: the library screen, the game screen in portrait and landscape with the touch controller and the M E N U pill, the pill menu's entries, the settings sections, TAStudio's piano roll, netplay (same Wi-Fi or room code) and save states](images/frontend/ios-layout.png)

![Wireframe of the MiSTer core's on-screen menu: the main page's 25 entries (file loaders, video, region, audio, controllers, cheats, the Vs. System sub-page, save states, rewind, reset, version), the Vs. System page's PPU and DIP switches, the button names, the keyboard shortcuts and the info messages; the game picture is an empty placeholder](images/frontend/mister-layout.png)

![Wireframe of the libretro core's options as RetroArch shows them: 16 options in three categories (Input: Four Score; Emulation: CPU overclock, sprite limit, per-game corrections, open-bus decay, late 2A03 repeated sample fetch, MMC5A, screen memory; Vs. System: DIP switches 1 to 8), with values, defaults and keys, and the flat list older frontends show](images/frontend/libretro-layout.png)

## Settings

Stored in `directories::ProjectDirs::config_dir() / "RustyNES" / "config.toml"`.
Includes: input bindings, audio device + latency + DRC, video filter
selection, pacing mode, rewind buffer size, run-ahead depth, default region
for region-less ROMs.

Where that is: `~/.config/rustynes/config.toml` on Linux (under
`$XDG_CONFIG_HOME` when it is set), and the platform's config directory on
macOS and Windows (`Config::default_path()`; `rustynes help config` lists the
paths). v3.7.2: a non-empty `RUSTYNES_CONFIG_DIR` replaces that directory (the
file is then `$RUSTYNES_CONFIG_DIR/config.toml`), and a non-empty
`RUSTYNES_DATA_DIR` replaces the data directory (save states, battery saves,
cheats, RA progress, per-game overlays), on every platform. CI uses them to
keep tests away from a real home; they also give a portable or second
profile.

**What cannot be read is kept (v3.8.2).** An entry of
`[graphics.palettes.palettes]`, `[graphics.shader_presets.presets]` or
`[input.latency_reports]` that does not load is left out of the settings, logged
with the reason, counted once in the status bar, and written back with its
values unchanged by every save (`Config::unread`); an entry saved under the same
name since takes its place. A cheat file or an FDS disk save that does not load
is copied to `<name>.corrupt.bak` before anything replaces it. Where that name
is taken it is `<name>.corrupt.2.bak`, up to `.corrupt.9.bak`: no copy is
replaced, and the same content is not copied twice (`atomic_write::set_aside`).
A value of the wrong kind in `config.toml` costs that setting alone (v3.8.3,
`Config::without_what_does_not_fit`): the log names it, and the file is copied the same
way, since the next save writes it without the value. Until then it put every setting back
to its default.
A copy is readable by its owner only, and copies of `config.toml` that were
wider are narrowed. Where no copy can be made, nothing replaces it: the cheats
are not saved, which the Cheats panel says, and the disk game plays on without
saving, as it does when its save cannot be read at all, which the status bar
says. `config.toml` follows the same rule: with no copy of it, no setting is
saved over it (`Config::kept_file`). Lines of the game-database overlay that are
no entry stay in it.

**Previous versions are kept (v3.7.2).** A save that CHANGES the file first
copies the current `config.toml` to `config.toml.bak`, shifting older copies to
`config.toml.bak.1` and `config.toml.bak.2` (three in all; the oldest is
dropped). Saving unchanged settings rewrites nothing and rotates nothing, so the
three backups are three genuinely different earlier configurations, not the
same session saved three times; it does still fsync `config.toml` and its
directory, so a retry after a save whose final directory fsync failed reports
that barrier's result instead of a bare success. A changed save runs in this
order:

1. **Stage the backup:** the current `config.toml` bytes are written to a
   fresh, exclusively created file beside it (a name already taken is skipped,
   up to eight) and fsynced. On Unix it is created at exactly `0600` and then
   set to `0600`, whatever the live file's mode or the umask: the config holds
   the RetroAchievements token, so no backup is readable by other users, and a
   read-only `config.toml` does not produce read-only backups. The renames
   below keep each file's mode.
2. **Rotate:** `.bak.1` becomes `.bak.2` (the old `.bak.2` is dropped), then
   `.bak` becomes `.bak.1`.
3. **Install the backup:** the staged file is renamed to `config.toml.bak`.
4. **Sync the backups' directory.** Backups live beside `config.toml` as named,
   so with `config.toml` a symlink into another directory they sit beside the
   link while step 5 syncs the target's directory; this fsync makes the new
   `.bak` durable either way.
5. **Replace the config** atomically (`atomic_write.rs`): temp file in the same
   directory as the (symlink-resolved) target, fsync, rename over it, then an
   fsync of that directory.

What a failure leaves depends on where it happens:

- **Step 1** (a full disk or a quota is the likely cause): nothing has moved.
  Every backup and the live file are exactly as before, the staged copy is
  removed, and the save reports an error.
- **Steps 2-3** (renames within one directory, which need no data blocks): the
  staged copy is removed and the save reports an error; the live file is
  untouched. The oldest slot the rotation was going to drop may already be
  gone, and `.bak` may be missing until the next save.
- **Step 4** (the directory fsync): the save reports an error before touching
  the live file; `.bak` is installed but its durability is uncertain.
- **Step 5, before its rename:** the live file is untouched and `.bak` already
  holds exactly its contents. A retry sees that and does not rotate again, so
  repeated failures cannot push older backups out. That shortcut is taken only
  for a `.bak` that is a regular file (a symlink at `.bak` is never followed;
  the normal path replaces it with a regular file), it tightens such a `.bak`
  to `0600` (falling back to the normal path if it cannot), and it still runs
  step 4, so a retry after a failed directory fsync makes `.bak` durable.
- **Step 5, after its rename** (the directory fsync): the NEW contents are
  installed as `config.toml`, with uncertain durability across a power loss,
  and the save reports that as an error; `config.toml.bak` holds the previous
  contents.

On Unix, every save narrows every existing backup slot to owner-only access
(`0600`; a stricter mode is kept): one that changes the settings, one whose
bytes equal the live file's (which writes and rotates nothing), and one that
creates a missing `config.toml` beside backups a deleted file left behind. A
symlink or other non-regular file in a slot is skipped, and a slot that cannot
be narrowed keeps its mode with a warning naming the path; neither fails the
save. Before this, only a save that changed the settings narrowed the slots,
so a backup an older build left at `0644` stayed readable by other local users
(and with it the `RetroAchievements` token) until the settings next changed.

The live `config.toml` is kept owner-only too. The shared atomic writer gives
a replacement the mode of the file it replaces, which suits battery saves and
states, so before this a `config.toml` left at `0644` was reinstalled at
`0644` on every save. A save that changes it now goes through the writer's
owner-only variant, which caps the inherited mode at `0600` when it creates
the replacement (a stricter `0400` is kept), so the guarantee does not depend
on being able to change the old file's mode: one another user owns, restored
with `sudo cp`, is still replaced by an owner-only file. A save whose bytes are
already in place writes nothing, so it narrows the live file instead, the way
it narrows the backups. A symlinked `config.toml` is handled at the real file
the save writes through to, and the link is left alone. A new `config.toml`
is created at `0600`.

The unchanged save can only change the mode of a file this user owns: a
`config.toml` another user owns (restored with `sudo cp`) stays as it is,
with a warning on stderr, until the next save that changes a setting
replaces it.

To roll back, copy a `.bak*` over `config.toml` while RustyNES is closed.

The settings window is the same tabbed UI the menu's View → Settings opens —
Video / Shaders / Audio / Input / Emulation — each tab routing to the matching
debugger-settings / input-rebind section so the live-apply plumbing is
shared (a present-mode / NTSC-filter / rewind change applies immediately).
v1.3.0 split the composable shader stack into its own **Shaders** tab and
renamed the latency/rewind tab to **Emulation**; the window also snapshots the
config before each frame and persists it if any control mutated it, so **every
setting in every tab auto-saves on change** (the per-control `save_config`
calls remain as a redundant backstop).

v1.0.0 added a `[ui]` section and a few top-level keys:

- `[ui] theme` — `light` / `dark` / `system` (egui visuals; `system` follows
  the windowing system's reported preference).
- `[ui] pixel_aspect_correction` — the NES 8:7 PAR toggle (default off).
- `[ui] show_fps` — show the FPS readout in the status bar.
- `[recent_roms] paths` — the File → Open Recent MRU list.
- `welcome_shown` — set the first time the welcome modal displays (so it never
  re-nags).
- `[input.system] fullscreen` (default `F11`) and `toggle_menu_bar` (default
  `M`).

## Save state files

- File extension: `.rns` (RustyNES State).
- Stored in `directories::ProjectDirs::data_dir() / "RustyNES" / "saves" / "<rom-sha256>" / "slot-N.rns"`.
- Format: tagged sections per chip with version header. See the module-level rustdoc of [`crates/rustynes-core/src/save_state.rs`](../crates/rustynes-core/src/save_state.rs) for the on-wire layout (`HEADER` magic + format version + truncated ROM SHA-256 tag, followed by `BUS / CPU / PPU / APU / MAP` sections in any order with per-section version bytes). The CHANGELOG `[Unreleased]` entries also document per-chip section version bumps as they happen (e.g., MMC5 v2→v3 when vertical split-screen landed).
- **A load that fails changes nothing** (v2.7.4, audit MOB-08). `Nes::restore`
  applies the bus sections before it checks the CPU section, so before v2.7.4 a
  blob rejected at the CPU stage left the bus from the blob and the CPU from the
  running game. A user-driven restore now snapshots the running machine first
  and puts it back on any failure.
- **The quiet path is all-or-nothing too** (v2.9.0, re-audit NC-03 / NL-01).
  v2.7.4 wrote here that "`restore_quiet` (run-ahead and netplay rollback,
  which only ever restore snapshots the core just wrote) skips the backup,
  because it is the per-frame hot path". The premise was false: the libretro
  core sends every `retro_unserialize` through `restore_quiet`, including a
  user's Load State, a state from an older core and a corrupt file, and the
  re-audit showed a rejected CPU section leaving the bus, PPU, APU and mapper
  from the rejected file under the running game's CPU. Both paths now take
  the backup, as a THM-less `snapshot_core_into` into a buffer pooled on the
  `Nes`, so the steady state allocates nothing for it. Measured roughly on
  nestest (release, a heavily loaded machine, not an A/B): the backup is about
  22 µs against about 850 µs for the restore itself, well under 1% of a
  frame. `restore` and `restore_quiet` now differ only in the rewind ring and
  the timeline generation.
- **What a load checks across sections** (v3.8.3). The CPU cycle and the frame
  number may not be past the master clock, which starts with them and runs
  several times as fast; the APU's two copies of the sample rate must agree and
  be one the region's clock can feed; the frame counter must stand inside its
  sequence. Each value on its own is well formed, and each accepted one
  stalled the emulator or panicked later. A Vs. DualSystem's two consoles may
  stand any distance apart, as they do after one jammed: `run_frame` lets the
  one behind catch up by at most 150,000 CPU cycles a call.
- **What waits for the host survives a refused load** (v3.8.3) whoever started
  it: `Nes::restore`, `SystemBus::restore`, a movie that cannot start, and both
  consoles of a DualSystem, whose timeline numbers and debugger records stay as
  well. `HardwareOptions::restore_after_playback`, which goes through a state of
  the console's own, keeps it too.
- **`SystemBus::restore` is all-or-nothing by itself too** (v3.7.4). It
  applies the BUS, PPU and APU sections as it walks them, and the mapper's
  `load_state` can refuse the MAP section only afterwards, so a direct caller
  of the bus (not going through `Nes`) was left with a hybrid. It now
  snapshots the bus first and puts it back on any failure
  (`a_refused_mapper_section_leaves_the_bus_unchanged`). `Nes`'s restore
  paths call the unchecked `restore_sections` instead, since they already
  back up the whole machine, so run-ahead still pays one backup per frame.
- **A Vs. `DualSystem` restore is atomic across both consoles** (v2.9.0,
  NC-05). `VsDualSystem::restore` applied main and then sub, so a rejected sub
  block left main on the file's timeline. Main is now snapshotted first and
  rolled back if the sub block fails.
- **The restored clocks are bounded absolutely, not only against each
  other** (v2.9.0, NC-04). v2.7.0 (F-05) rejects a CPU master clock and PPU
  clock more than 1,024 master clocks apart. A crafted state with both just
  below 2^64 passed that, then the CPU clock wrapped and the PPU never ticked
  again. Either clock above 2^62 is now refused: about 6,800 years of
  emulation at the NTSC master clock, with 20,000 more before a wrap.
- **The header's ROM hash tag is not checked on restore, by decision**
  (v2.9.0, NL-01). The tag is the first bytes of the SHA-256 of the whole
  file *including* its iNES header, so a check would reject every legitimate
  state after a header-only fix to the same dump (a corrected mapper number,
  mirroring or battery bit). `Nes::restore` has always documented loading
  from a different ROM as allowed; the per-section validation is what keeps
  a foreign state from crashing the core. A PRG+CHR-keyed tag would make the
  check possible and is a format change for the maintainer to weigh.
- **A state restores the input device it was recorded with, by decision**
  (v3.7.4, IN-6). The BUS section carries each port's expansion device (a
  tag byte plus that device's fields) and the Four Score flag, and the
  restore re-attaches exactly those. A state recorded with a Zapper or a
  Four Score therefore loads into a standard-controller session with no
  error and switches the session to the state's device, and a standard
  state unplugs a session's Zapper. The state is a whole-machine snapshot:
  this keeps replays, rewind, run-ahead and netplay rollback deterministic,
  and refusing would break ordinary loads (Stella, by contrast, refuses a
  state whose controller differs). Pinned by
  `crates/rustynes-core/tests/save_state_input_device.rs`.

Since v3.8.4 a state of a console of another region (PAL on an NTSC cartridge, or the other
way round) is refused: the clock dividers come from the cartridge, so its chips would run in a
machine that never was.

## Battery saves (`.sav`, native, v2.7.3)

A cartridge's battery-backed RAM — the in-game save — is kept in
`<data_dir>/battery/<rom-sha256>.sav`, the raw bytes of `Nes::save_data()`
(`sram()` on most boards; the self-flashable ones save their flash image, a few
save an EEPROM or part of their RAM, and some only when the header declares a
battery: `docs/mappers.md`, "Battery saves"). Before
v2.7.3 the desktop kept no such file: an in-game save survived only inside a
save state. The module is [`battery_save`](../crates/rustynes-frontend/src/battery_save.rs).

- **Only a cartridge whose header sets the battery bit** (`Nes::has_battery()`)
  is persisted. `sram()` is not that question: NROM, MMC1 and MMC3 expose work
  RAM through it whatever the header says.
- **Loaded** at ROM load, under the same `EmuCore` lock that installs the `Nes`,
  so no frame runs first. Written through `write_atomic` when the live bytes
  differ from the last write: compared once a second while running, and always
  at ROM switch, close and exit. "Clean" means equal to the last write. Since
  v3.2.0 a board may also report a dirty flag (`Nes::is_save_data_dirty`); only
  the self-flashable GTROM and UNROM 512 do, whose save data is the whole PRG
  image, and while one reports clean the comparison is skipped. Each sets the
  flag on every path that can change its save data (a program write, a state
  load, a power-on clear, `save_data_mut`), since a missed path is a lost save.
  A new save file is created owner-only (`0o600`) on Unix; an existing one keeps
  its mode (`write_atomic`).
- **The periodic write runs with the lock released.** `BatterySave::due_write`
  copies the changed bytes under a brief `EmuCore` lock; the write, which fsyncs,
  happens after the lock is dropped, and `written` records the outcome. A failed
  write is retried at the next comparison; the first failure of a run is also
  shown in the status bar, once, not every second. The
  forced writes at switch, close and exit stay under the lock, because they must
  land before the `Nes` they copy from is replaced.
- **Never clobbers a save it did not read.** A `.sav` whose length (from its
  metadata, checked before any read) is not the cartridge's save size, or that
  cannot be read, is left untouched and the session is not persisted. The
  reason is shown in the status bar as well as logged.
- **The board names the sizes it takes (v3.4.0).** "The cartridge's save
  size" is `Nes::accepts_save_len`, and the file is loaded with
  `Nes::load_save_data`, not by a host-side length comparison and copy. Every
  board takes exactly its `save_data()` length except one whose save grew in
  a release: mapper 157 with the cartridge's own X24C01 (*Battle Rush*) saves
  384 bytes since v3.4.0 (the main unit's 24C02, then the cartridge chip;
  `docs/mappers.md`, mapper 157) and still loads the 256-byte v3.3.0 file into
  the 24C02, with the cartridge chip erased. The next write stores 384. The
  web store and the mobile bridge (`NesController::load_battery_ram`, and
  `accepts_battery_ram_len`, which the Android and iOS hosts ask before
  reading the file) follow the same rule. Pinned by
  `a_datach_save_keeps_both_eeproms` and `a_v3_3_0_datach_save_still_loads`
  here, `a_datach_record_restores_both_eeproms_and_its_v3_3_0_size` (web),
  `a_datach_save_round_trips_both_eeproms_through_the_bridge` (mobile), and
  `a_battery_save_of_an_accepted_earlier_size_is_read` (the Android saver,
  JVM). The iOS `BatterySaver` change is not compiled on this project's Linux
  hosts; its CI job builds it.
- **Keyed on the full-file hash**, like save states, so a header correction
  starts a new file; the old one is kept.
- **Loading a save state** restores the save RAM it captured, and the next
  comparison writes that to the `.sav`, as on a console.
- **A Power Cycle keeps the save (v2.9.0).** `Nes::power_cycle` keeps
  battery-backed RAM, as a console does, and still clears volatile PRG-RAM and
  CHR-RAM. Until v2.9.0 it rebuilt the mapper with ALL cartridge RAM cleared, so
  from v2.7.3 a Power Cycle (F3 or the menu) made the next comparison write zeros
  over the `.sav`. Pinned by `a_power_cycle_keeps_the_save`.
- **Power-on movies start from cleared save RAM (v2.9.0, maintainer
  decision).** Recording and playing a `StartPoint::PowerOn` movie goes through
  `rustynes_core::power_on_for_movie`: a power cycle, then cartridge RAM zeroed,
  which is what a fresh load with no `.sav` holds. A movie therefore replays the
  same way whether or not a save exists. The emulator's copy is cleared, not the
  file, and **the movie session stops the file being written**: a movie's RAM
  is the movie's, not the player's. The desktop writes any pending change
  first, then unbinds the `.sav` until the ROM is reloaded
  (`EmuCore::start_sandboxed_session`, used by power-on recording, playback, movie
  import and TAStudio); the mobile bridge keeps reporting the RAM from before
  the session through `battery_ram` until the next `load_rom`. Before this, the
  writer compared only "live vs last write", so the cleared RAM was written
  over the save at the next comparison (Copilot on #561). A movie that fails
  to start (another ROM's) changes nothing and saving continues. Pinned by
  `a_power_on_movie_does_not_overwrite_the_save` (desktop) and
  `a_power_on_movie_does_not_reach_the_save` (mobile).

  TAStudio refuses to open while a movie is playing or recording, or under
  netplay: it power-cycles the console, which would continue the movie from a
  state it never recorded, or desync the peer.

  **TAStudio opens at power-on (v2.9.0, NF-10, maintainer decision).** A
  `TAStudio` project exports as a power-on movie, so opening the panel now
  restarts the game through the same `power_on_for_movie` and anchors frame 0
  there (`TasEditor::new_from_power_on`). It used to anchor on the running game,
  so a project started mid-game exported a movie that replayed from power-on
  instead; `the_frame0_anchor_is_the_state_the_exported_movie_starts_from` pins
  it.

  **TAStudio holds its frame-0 options (v2.9.9, NF-14).** The export records
  the options the frame-0 state was built under, and every seek and recorded
  frame now runs under them too (`HardwareOptions::apply_live`, as movie
  playback holds a movie's). A cheat or a Settings change made while the editor
  is open therefore does not reach its re-emulation; before, the greenzone
  showed the changed run and the exported movie replayed the original one.

  *Correction:* v2.7.3 recorded this as a known limitation, saying playback
  "power-cycles the console, which does not clear cartridge RAM". That was
  wrong in the other direction: the power cycle did clear it, battery RAM
  included, which is the Power Cycle defect above. A power-on movie never
  inherited a loaded `.sav`; a Power Cycle erased one.
- Not persisted: a Vs. `DualSystem` cabinet (none of the four boards has a
  battery), the lightweight `wasm-canvas` embed, and mobile (v2.7.4). The
  wasm-winit web build persists to `IndexedDB` from v2.9.7 (next section).
- **The policy is shared with the web build (v2.9.7).** Which cartridges
  persist, the once-a-second period and the "only when changed, baseline moves
  only on success, report the first failure once" rule live in
  [`battery_policy`](../crates/rustynes-frontend/src/battery_policy.rs);
  `battery_save` keeps only what is specific to a file (the path, the metadata
  size check, the bounded read, the atomic write).

## Leaving a game or the program (v3.8.3)

Quit (menu, `Esc`, window close), File > Close ROM and opening another game, or the same
one again, end what is running. `app/leave_ops.rs` first counts what would be lost:

| What | Asked about on | "Save" does |
| --- | --- | --- |
| The game's battery RAM or disk, when it cannot be written | all three | tries the write again |
| A `TAStudio` project that differs from its file | all three | opens the project save dialog |
| A movie recording, or a finished one that could not be written | Quit (a ROM change offers a recording for saving by itself) | opens the `.rnm` save dialog |
| The HD-Pack Builder's tiles | Quit (they outlive a ROM change) | opens the folder dialog |
| An A/V recording | Quit | nothing to do: it is finished, and the program closes when that is done |

With nothing on the list the game goes at once. Otherwise the shell shows a window with one
row for each, *Keep playing* and *Go on without saving* (`UiShell::leave`,
`MenuAction::Leave`). The game runs on behind it, and nothing has been ended: a chooser that
is cancelled or a write that fails leaves its row there. When the last row is done the game,
or the program, goes by itself.

- **The game stands still while it is replaced.** `App::may_leave_game` holds the emulation
  thread (`EmuControl::set_changing_game`), writes the save and keeps the thread held until
  the next console is installed or the load has failed. An FDS disk that is opened again is
  built from its `.fds.sav`; the game used to run on between that read and its own last
  write, which the new console then wrote over.
- **The disk's file follows the disk in the drive (v3.8.3).** Whether there is something to
  store is the host's question, and a snapshot can only say what was so when it was made. So
  `Nes::restore` (a loaded state, a step back in the rewind buffer) answers it anew, for every
  host in one place: yes if a write still waited, and yes if the state brought another disk.
  `Nes::restore_quiet` leaves it: run-ahead and netplay go back to where the game stands, and
  the flag of that moment is in their snapshot. The libretro core loads every state quietly and
  compares contents instead (`persist_fds_disk`), for it cannot tell a player's load from
  run-ahead's. Neither is part of the state format.
- **Shutting down happens once, however the event loop ends** (`App::shut_down`): from
  `about_to_wait` on a quit, and again after `run_app` returned, for winit need not come to
  `about_to_wait` after an exit it was told of elsewhere. If nobody could be asked, an
  unsaved movie, project or HD-pack capture is written to `<data_dir>/recovered/`.
- **"Go on without saving" is for the leave it was said of** (`LetGo`): that leave and the
  rows that were on the list. Another leave drops it. If something new is in the way when
  the leave is tried again, a save that fails only then, the whole list is shown again. Only
  a quit keeps it beyond that one try, because it ends the program or waits, in sight, for
  an A/V recording to be finished. If the loop ends in some other way during that wait,
  everything unsaved is recovered: the game went on behind it.
- **A quit holds the game from its last look at the save until the thread has ended**
  (`App::about_to_quit`, which shuts down itself). A frame in between could write into a
  save that then fails, with nobody left to ask.
- F7 and F8 are refused while a movie records, as the menu greys them: they threw the
  recording away.

The tests are in `app/leave_tests.rs`.

## Battery saves in the browser (`IndexedDB`, wasm-winit, v2.9.7)

The web build keeps each battery cartridge's save RAM (`Nes::save_data()`, so
GTROM / UNROM 512 flash saves too) in the browser, under the same rules as the
desktop `.sav`. The decisions are in
[`web_battery`](../crates/rustynes-frontend/src/web_battery.rs), a state machine
compiled on wasm32 and natively under `cfg(test)`, so every rule is tested
headless; `wasm_idb` only moves the bytes.

<!-- Diagram source: images/frontend/browser-saves.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/frontend/browser-saves-dark.svg"><img src="images/frontend/browser-saves-light.svg" alt="State diagram of battery saves in the browser: from Off, a battery cartridge loading goes to Pending; Pending goes to Armed when a stored save is read and accepted or there is none, and back to Off when it is unreadable or the wrong length, or when a cartridge without a battery loads or a session starts; Armed writes when the bytes changed, goes back to Pending when another battery cartridge loads, and to Off when a cartridge without a battery loads or a session starts"></picture>

The state machine of `web_battery` (`State::Off`, `Pending`, `Armed`). In
`Pending` emulation waits for the read. In `Armed` the save is compared every 60
frames and written when it changed, and written at once when the page is hidden.
Leaving `Armed` for a ROM change or for a movie, TAStudio or netplay session
writes first, then lets the record go; a write the browser refused is kept and
tried again about once a second. While a session holds the save RAM the status
bar says **Saving is off: load the game again**.

- **Where.** The `rustynes` `IndexedDB` database, object store `save-states`
  (the one the save-state slots use), key `"<rom-sha256-hex>:battery"`; the value
  is the raw bytes. Where `IndexedDB` is unavailable (some private-browsing
  modes) the `localStorage` fallback holds it base64-encoded under
  `rustynes-battery-<hex>`, as the save-state slots fall back.
- **Why a key and not a new object store.** A new store means opening the
  database at version 2, and an open at a new version is *blocked* while any
  other tab holds version 1. Every earlier build opened it without an
  `onversionchange` handler, so an old tab never lets go, and the restore below
  would wait for the user to close it. A key suffix keeps version 1 and cannot
  meet a slot key (`"<hex>:slot<N>"`).
- **Restored before the first frame.** The read is asynchronous, so a battery
  cartridge is installed *pending*: `EmuCore::produce_one_frame` produces
  nothing until the read lands in `EmuCore::restore_web_battery`. Every outcome
  of the read releases the gate. A read that lands after the user loaded
  another ROM, or after a movie or netplay session took the save RAM, is
  discarded. Pinned natively by
  `a_pending_browser_battery_read_holds_the_first_frame`.
- **Written on the desktop's cadence.** Compared once per 60 produced frames,
  written only when the bytes differ from the last write that succeeded; a
  failed write (a full quota) is retried and reported in the status bar once. A
  periodic write waits while an earlier one is still in flight; a forced write
  goes out only when the bytes moved on from the one in flight.
- **Flushed when the page is hidden.** `visibilitychange` to `hidden` (and
  `pagehide`) forces a write, because a closing tab gets no reliable later
  event in which an asynchronous write could finish. Loading another ROM,
  closing the ROM, and starting a movie, a TAStudio session or a netplay connection force one too.
- **A refused write outlives its game** (v3.8.0). The last write of a game that is
  closed, changed or handed to a session is held until the browser has stored it,
  tried again about once a second, and taken back by the game if it is loaded
  first (`WebBattery::retry`).
- **Sessions leave the record alone** (v3.8.0). Netplay, a movie and TAStudio
  replace the save RAM, so the record is let go when one starts and nothing is
  stored until the game is loaded again. The netplay tick that completes the
  handshake waits until the browser holds the save as it is now, for ten seconds
  at most, after which the attempt ends with the reason. An attempt that fails
  before it has touched the console changes nothing. The game runs on, and the
  lobby keeps the reason; one that fails later stands until Leave. A movie or TAStudio cannot
  wait, and reports a write refused afterwards. Leaving netplay
  loads the game again with the player's save, and loading another game ends the
  session first. `EmuCore::saving_is_off` holds from the moment a session lets a
  save go until the game is loaded again (or power-cycled, v3.8.2), past the end of a
  movie too, and the
  status bar shows **Saving is off: load the game again** all that time, on the
  desktop as well. Until v3.8.0 netplay and movies kept the record bound, and the
  session's RAM was stored over the player's save.
- **Two stores, one rule** (v3.8.3, `web_store.rs`). A save goes to `IndexedDB`, and to
  `localStorage` when that refuses or is not there. A record is replaced only by
  something known to be newer: a save put into `localStorage` because `IndexedDB`, which
  this session had read, would not take it is marked as newer, is the one read at the next
  visit, and goes when `IndexedDB` has taken it. A session for which `IndexedDB` did not
  open at the start does not know what is there: it saves to `localStorage` without the
  mark and never to `IndexedDB`, and at the next visit a record in `IndexedDB` comes
  first. A read that failed, and a page that may use neither store, is not "no save": the
  session then plays without saving and says so.
  **What does not follow is kept before anything takes its place** (v3.8.4), under the
  record's name and `:apart` (`:apart.2` to `:apart.9` after it), and a message says so. A
  session knows what it goes on from in each store, and a copy in `localStorage` says which
  record it follows from. So a copy comes first only while that is still the record; a save
  that no store would take, held in memory until the game is opened again on the same page,
  goes on only if what is loaded then is what it was played from; and a write removes the
  copy in `localStorage` only if it is the one that this session knew. Anything else there
  is kept first. If no copy can be made, nothing is replaced. If a copy that is over cannot be
  removed, `IndexedDB` notes that (`:local-over`). The notes of a record are counted, and a
  note names its copy: no clock is asked. The page has no command to go back to a save that
  was kept apart; the browser's own storage tools show it.
  Three things this cannot do. Two pages that play the same game at once: the last save
  counts. A save went to `localStorage`, and later the browser no longer lets the page use
  that at all: the older record is loaded, and nothing can know of the newer one. And a browser
  that forgets what it stored.
  Save states follow the same rule, and a slot that could not be read says that instead of
  "empty". A state is loaded when its read ends only if that would still be allowed then:
  a movie, a session or another game may have begun meanwhile.
- **Never clobbers a record it did not read.** A record whose length is not
  one the cartridge takes (`Nes::accepts_save_len`; since v3.4.0 that includes
  the Datach's 256-byte v3.3.0 save beside its 384-byte image), or a store that
  could not be read, leaves the session unpersisted and the record untouched,
  with the reason in the status bar.
- **Every sequence, natively** (v3.8.4). What a read or a write does step by step is in
  `web_keep.rs`, against a trait for the two stores. `web_keep_model.rs` runs that code on
  a model of a browser, with one page and with two. Wherever it waits, everything else that
  can happen is tried: another step of the page, one of the other page, any call failing,
  the page being closed. After each step no stored save may be lost, nothing older may be
  loaded, and nothing may be kept apart or left unstored without a word. It names the
  shortest sequence that ends badly. What it takes for granted is in a table at its
  top, with the reason for each; how far it goes is in its tests.
- **One step at a time with a record** (v3.8.4). What a page does with a save or a slot runs
  in the order in which it was asked for. A game can be left and loaded again while its last
  write is on its way, and the load then finds what that write has left.
- **Checked in two browsers.** The rules are pure and tested natively
  (`web_store.rs`, `web_battery.rs`); what moves the bytes (`wasm_idb.rs`, the page-hide
  listener) runs only in a browser, where `tests/web/test_saves.py` drives it in Chromium
  and Firefox, with an `IndexedDB` that is refused among other things.
- **A game that does not start changes nothing** (v3.8.3). The file picked in the page
  becomes the game only once its console is built, so a file that is none leaves the
  running game, its name and its image as they were, with a message. A disk picked before
  its BIOS waits for it and starts when it comes. The status bar has the file's name.
- **No graphics** (v3.8.3). A browser with neither WebGPU nor WebGL 2 is told so on the
  page, where there was a black canvas and a line in the console.

## What a movie records and a netplay peer must match (v2.9.8)

**Maintainer decision, 2026-10-01: a replay or a peer must never silently
diverge.** Until v2.9.8 a `.rnm` recorded the ROM and the input stream and
nothing else, and netplay compared only the ROM, so every host knob that changes
what the console does was whatever the player happened to have set. Record on
the Famicom model, replay on the NES model, and the replay ran a different
machine without a word.

### The record

`rustynes_core::HardwareOptions` holds every host-settable option that changes
emulation; `rustynes_core::BoardDescription` holds what the cartridge header
told the core to build. The `.rnm` format 3 epoch (`MOVIE_FORMAT_VERSION` 3,
ADR 0028's rule) stores both in a length-prefixed OPTIONS block after the fixed
header, and widens the per-frame record from 3 bytes to 5 so Four Score players
3 and 4 are recorded too (`FrameInput` gained `p3` / `p4` and became
`#[non_exhaustive]`). **v2.9.9 moved the epoch to format 4**
(`MOVIE_FORMAT_VERSION` 4, core re-audit NC-10): the board description also
carries the PRG-ROM and CHR-ROM sizes and the header's byte-6 nametable wiring
bits (`Cartridge::nametable_wiring_bits`, bits 0 and 3), because one ROM body
split 2x16K PRG + 4x8K CHR or 1x16K + 6x8K, or a mapper 30/218 image differing
only in those bits, builds a different machine under the same identity. A
format-3 movie is refused, as format 1 and 2 already were. **v3.0.0 moved it
to format 5** (`MOVIE_FORMAT_VERSION` 5, ADR 0045): the fixed header records
`rustynes_core::EMULATION_EPOCH` straight after the format version, so a movie
says which emulator *behaviour* it was recorded on as well as which options
and board. A format-4 movie is refused as too old, and a format-5 movie from
another epoch fails with `MovieError::EpochMismatch`, naming both epochs. The
epoch is raised whenever a change alters emulated output; the bump rule is in
ADR 0045. **v3.1.0 moved it to format 6** (`MOVIE_FORMAT_VERSION` 6, minimum
6): the options record gains the CPU-multiplier overclock and the sprite-limit
option, so a format-5 movie is refused as too old (every one of them was
recorded under epoch 1 or 2, which v3.1.0 refuses anyway). Unlike the
extra-scanline overclock, which a recording holds at stock, the CPU
overclock is recorded as set and replayed with it. Since
v3.8.3 it says which header format the board came from, whether an EPSM is attached and
how much of the RAM keeps its contents: one body under two such headers had passed for one
machine. Bit 7 of its last byte announces them, so older files read as before and say
nothing about them. CHR-RAM that keeps its contents is announced by bit 6, where there is some.

- **Playback applies the options before frame 0** (`Movie::seek_to_start`), so
  the replay does not depend on the player's settings, and the desktop and mobile
  hosts re-assert them before every frame (`HardwareOptions::apply_live`) against
  a Settings change, the cheat panel's per-frame resync or a game-database edit
  made mid-movie. When playback stops, the player's options come back
  (`HardwareOptions::restore_after_playback`; `MovieUi::stop_playback`). Settings
  changed during playback therefore take effect when it stops.
- **Recording captures the options once**, at the start, and holds them for the
  length of the recording. The overclock is held at stock timing while recording
  (the v2.9.7 rule), so a recording always says 0 extra scanlines; a playing
  movie runs whatever its own record says.
- **A ROM change ends the session** (v2.9.9, NF-12). Every install and Close ROM
  goes through `EmuCore::set_nes` / `set_dual` / `clear_rom`, which stop playback
  (nothing to restore: the new console is built from the player's settings) and
  finish a recording, which the app then offers through the usual `.rnm` save
  dialog (a download in the browser). Before v2.9.9 the session ran on and held
  the old game's mirroring override and Game Genie codes against the new game.
- **What cannot be applied is checked**: the ROM identity, the region, and the
  board (mapper, submapper, mirroring, console type, `DualSystem`, PRG-/CHR-RAM
  size, battery, trainer, and since format 4 the PRG-/CHR-ROM sizes and the
  nametable wiring bits). Since v2.9.8 `Nes::rom_sha256` excludes the 16-byte
  header, so the board is what tells a re-headered dump or a changed database
  correction apart; a mismatch refuses with the field named
  (`MovieError::BoardMismatch`, `RegionMismatch`).
- **Older movies are refused** (`MovieError::FormatTooOld`): a v1 or v2 `.rnm`
  does not say which machine it ran on, and a v3 one does not say which ROM
  split or wiring it ran on. So is a movie whose start point embeds a
  save state older than the `.rns` epoch 3 (`MovieError::StartStateTooOld`); both
  errors say to re-record. The maintainer accepted breaking them.
- **Foreign imports** (`.fm2`, `.bk2`, `.fcm`, `.fmv`, `.vmv`) record the stock
  NES explicitly (`HardwareOptions::default`) with no board, plus the one
  option a format declares: an `.fm2` with `fourscore 1` records the Four Score
  plugged in and keeps all four pads.
- **Raw RAM cheats are suspended while a movie records or plays.** They are
  frontend pokes after each frame that a `.rnm` cannot carry. Game Genie codes
  are core state and are recorded. Netplay frames get no such poke either. A
  `TAStudio` session suspends nothing while the game runs, but its seeks re-emulate
  without the pokes. On phones, where a RAM edit is a single write, the bridge refuses
  it during a movie or netplay (v3.8.2; until then it went through).
- **No recording over live ROM edits (v3.7.0).** While the debugger's
  live-patch recorder holds a PRG / CHR edit, F6 / F8 (and the menu and
  replay-panel buttons that call them) and opening TAStudio are refused with
  the reason on the status bar (`EmuCore::recording_refusal`): a movie stamps
  the clean ROM's identity and would replay as another game on it. Save the
  patch and load the patched ROM, or use the memory panel's **Reset edits**.
  RAM pins alone do not refuse it. `docs/live-patch-recorder.md` section 5.
- **Power-on movies keep the options through their power cycle.**
  `power_on_for_movie` captures the options, power-cycles, and re-applies the
  live ones. Until v2.9.8 `Nes::power_cycle` rebuilt the PPU and dropped OAM
  decay and the overclock, so a recording started with OAM decay off whatever
  the player had set; the cycle now keeps them itself, and the re-application
  guarantees the options whatever a cycle does.

### The non-controller inputs (v3.5.0, format 7)

`.rnm` format 7 (`MOVIE_FORMAT_VERSION` 7, minimum 7; `T-MOVIE-INPUT-STREAM`,
backlog CR-03) records every input `Nes` accepts besides the controllers, in
`FrameInput::extra` (`rustynes_core::ExtraInput`): each port's expansion device
and the fields its host sets (`DeviceInput`: Zapper aim and trigger, Vaus
position and fire, the Power Pad and Family Trainer masks, the SNES mouse's
deltas, buttons and sensitivity, both keyboards' rows, both Hyper Shots), the
Famicom microphone, the Vs. coin acceptors and service button, the inserted FDS
disk side, and a Datach barcode scan. The set was enumerated from `Nes`'s
setters; the survey table above gives the verdict for each.

- **Captured from the machine, not from the host.** `FrameInput::held_on` reads
  the levels the host has set (`ExtraInput::capture`), so every recorder --
  desktop, browser, Android and iOS -- records them with no change of its own.
  A barcode is an event, not a level: `Nes::barcode_this_frame` holds a scan
  from `scan_barcode` until the next `run_frame` starts, which is exactly the
  window a recorder reads in.
- **Applied as the host applied them.** `FrameInput::apply_to` writes the
  devices, microphone, coin and service every frame, as a host's per-frame call
  does; it changes the disk only when the recorded side differs (an insert
  resets the head and opens the not-ready window, so repeating it would not be
  the same input); and it swipes a recorded barcode.
- **Stored as changes.** On disk the levels are an INPUT EVENTS block after the
  5-byte records: a `u32` count, then events of a `u32` frame, a kind byte and a
  payload, written only where a frame differs from the one before (plus every
  scan). A controller-only movie spends four bytes on it. The decoder is strict
  (events in order and inside the movie, values a device can hold, no event
  that changes nothing) so a parsed movie re-encodes to the same bytes.
- **`None` means "leave it alone".** A frame from an importer, a TAStudio blank
  frame or an input macro has `extra: None`, and playback drives its
  controllers only, as before v3.5.0. The neutral `ExtraInput` is a real input
  (no device, disk ejected), so a blank frame does not unplug the Zapper or
  eject the disk.
- **A format-6 movie is refused** as too old (`MovieError::FormatTooOld`, which
  says the movie does not record everything a faithful replay needs and to
  re-record it). The emulation is unchanged, so `EMULATION_EPOCH` did not rise.
- **The attestation folds it in** (attestation version 3), so an edited
  non-controller input fails `rustynes verify`.
- **Netplay does not carry it, unchanged by design.** A session exchanges one
  controller byte per player per frame, and the netplay tick drives
  `set_buttons` only: it never feeds an expansion device or the microphone, and
  disk swaps and barcode scans are refused during a session. So nothing diverges
  -- the inputs are simply not available in netplay. Carrying them is a protocol
  change (a wider input cell, and a prediction rule for an aim point) and is
  left as a feature, not a fix. One exception was found while checking: the Vs.
  coin (`F10`) was not refused during a desktop netplay session, so a coin
  inserted on one peer reached only its own console. v3.5.0 refuses it there,
  through `session_policy::refusal` (see "Session lockouts" above).
- **The gate**: `crates/rustynes-test-harness/tests/movie_input_stream.rs`
  records a Zapper, a Vs. System and an FDS movie (synthetic ROMs and a
  synthetic BIOS, so it runs in the default build) and requires the replay to
  match per frame on the framebuffer, the audio and the full save state; it
  also requires that dropping each event kind makes the replay differ.

### Netplay

The `Sync` handshake carries a `rustynes_netplay::SessionIdentity`: the
emulation epoch, the ROM hash, and `rustynes_core::config_digest`, SHA-256 over
the region, the board and the options (`PROTOCOL_VERSION` 7, magic `"RNE7"`,
since v3.1.0; protocol 6 / `"RNE6"` from v3.0.0, ADR 0045). Protocol 7 keeps
protocol 6's 72-byte `Sync` and changes the magic because the options encoding
under the configuration hash gained two fields: a v3.0.x peer with the same
settings would otherwise hash differently and be refused as a settings
mismatch, the wrong reason. Its `"RNE6"` is now one of RustyNES's older magics,
refused as another emulator version naming its epoch.

**Protocol 8 (`"RNE8"`, v3.2.0)** adds `NetMessage::InputBatch` (tag 6): the
retransmit window resends each run of consecutive locally-authored inputs as one
datagram (tag, player, LE start frame, a count byte, then that many inputs; at
most 255, and the window is 65 frames) instead of one `Input` per frame. The
`Sync` layout is unchanged; a v3.1.x peer's `"RNE7"` joins the older magics and
is refused naming its epoch, because it would drop every batch as an unknown
tag and so never recover a lost input. The spectator folds a batch in exactly as
it would the same inputs sent one by one. Neither transport filters datagrams by
source after a peer is adopted: a filter was tried and removed, since it ended
the session on a NAT rebinding or an IPv4-mapped address and authenticated
nothing (`connection.rs` says why at `poll`).

- **Another epoch is refused first**, as another emulator version:
  `DisconnectReason::EmulatorMismatch` / `NetplayError::EmulatorMismatch` /
  `MeshError::EmulatorMismatch`, worded by
  `rustynes_netplay::emulator_mismatch_text`.
- **Older peers are named, not timed out.** A `Sync` under RustyNES's own older
  magics (`"RNES"`, `"RNE5"`) decodes at exactly its own length and is refused
  the same way, so a v3.0.0 player is told the peer runs an older version
  instead of watching the handshake time out. The older peer cannot be changed,
  so on its side it still times out.
- **Another configuration is refused next.**

Peers whose configuration differs refuse to connect:
`DisconnectReason::ConfigMismatch` / `NetplayError::ConfigMismatch` /
`MeshError::ConfigMismatch`, and the HUD tells both players to match their
emulation settings. **The guest does not adopt the host's options**: adoption
would silently rewrite the guest's console model, RAM fill or cheats, the same
silent change in the other direction, and the power-on options would need a
coordinated re-power-on after the handshake. A refusal is explicit and costs one
retry. The handshake covers the options at connect time; a change made during a
session is caught by the periodic desync checksum, not prevented. Signaling
rooms still match by ROM only, so a mismatch is reported at the UDP handshake,
where it has its own reason.

### The survey

Every `Nes` setter (and the frontend-side knobs) with its verdict. "Yes" means
it changes what the deterministic core computes and is therefore recorded or
compared.

| Knob | Determinism | Handling |
| --- | --- | --- |
| `set_console_model` (NES / Famicom) | yes: the PPU warm-up and Reset wiring | option |
| `set_ppu_revision` | yes: the `$2003` OAM corruption on `Rp2c02G` | option |
| `set_cpu_2a03_revision` | yes: the DMA unit's extra halt-read | option |
| `set_oam_decay` | yes: OAM rows decay | option |
| `set_open_bus_decay_cycles` (v3.7.4) | yes: how long a PPU open-bus read returns the last value | option (`.rnm` format 9) |
| `set_dmc_unexpected_reload` (v3.8.0) | yes: a second DMC fetch at one alignment in 216 | option (`.rnm` format 10) |
| `set_mmc5_revision` (recorded since v3.8.0) | yes: `$5010` bit 0 and the `$5209` / `$520A` timer IRQ, on mapper 5 | option (`.rnm` format 10) |
| `set_power_on_ram` (Zeroed / Seeded / Filled) | yes: work RAM at power-on | option |
| `set_power_up_palette` | yes: palette RAM at power-on, readable by games | option |
| `set_extra_scanlines` (overclock) | yes: CPU time per frame | option |
| `set_four_score` | yes: `$4016` / `$4017` reads 9-24 | option |
| `set_zapper_temporal_light` | yes: the Zapper light answer | option |
| `set_vs_dip` | yes: `$4016` / `$4017` upper bits on Vs. carts | option |
| `set_vs_ppu_type` | yes: on a 2C05 the `$2002` ID bits and the `$2000` / `$2001` swap, not only the palette | option |
| `set_mirroring_override` | yes: nametable mapping | option |
| `add_genie_code` / `remove_genie_code` / `clear_genie_codes` | yes: CPU reads are substituted | option |
| Region (header, after game-database correction) | yes: clock dividers | checked, not applied |
| Cartridge header (mapper, submapper, mirroring, RAM, battery, trainer, console type, format) | yes: the machine built | checked (`BoardDescription`) |
| `set_buttons` ports 0-3 | yes: input | the per-frame input stream |
| `set_expansion_device`, `set_zapper`, `set_paddle`, `set_power_pad`, `set_snes_mouse`, keyboards, Family Trainer, Hyper Shots | yes: input | the per-frame input stream (`ExtraInput::devices`, format 7; v3.5.0) |
| `set_microphone` | yes: `$4016` bit 2 | the per-frame input stream (`ExtraInput::microphone`, format 7) |
| `insert_coin` / `clear_coin` / `set_vs_service` | yes: Vs. inputs | the per-frame input stream (`ExtraInput::vs_coin` / `vs_service`, format 7) |
| `set_disk_side` | yes: FDS drive state | the per-frame input stream (`ExtraInput::disk_side`, format 7) |
| `scan_barcode` (Datach, mapper 157) | yes: the reader's bit stream | the per-frame input stream (`ExtraInput::barcode`, format 7: the frame the scan preceded) |
| `set_hori_track`, `set_network_controller` (v3.7.4) | yes: `$4017` / `$4016` D1 | the per-frame input stream (`ExtraInput::devices`, device tags 10 and 11) |
| `set_data_recorder_attached`, `set_tape_mode`, `tape_rewind` (v3.7.4) | yes: `$4016` D1 | the per-frame input stream (`ExtraInput::tape`, event `0x08`; `ExtraInput::tape_rewind`, event `0x09`) |
| `tape_load_wav` (v3.7.4) | yes: the tape the game reads | not recorded: the tape is a medium the host loads; refused while a movie records or plays or netplay runs (`TimelineAction::TapeLoad`) |
| `set_disk_write_protected` | yes: `$4032` bit 2 and dropped writes | not recorded: a property of the medium the host sets at load, never during play |
| Reset / Power Cycle (`reset`, `power_cycle`) | yes | not recorded; refused while a movie records or plays (`session_policy`) |
| Raw RAM cheats (frontend) | yes: post-frame pokes | suspended while a movie records or plays |
| Live ROM edits (`Nes::debug_poke_rom`, debugger) | yes: the program and patterns | not recorded; refused while a movie records or plays or TAStudio is open, and a recording cannot start while one exists (v3.7.0) |
| `set_fast_dotloop` | no: byte-identical by proof (`fast_dotloop_diff`) | preserved across `power_on_for_movie`, not recorded |
| `set_custom_palette` | no: presentation (the RGBA LUT) | not recorded |
| `set_apu_channel_mask` / `set_apu_channel_gain` / `set_apu_filter_model` | no: applied to the mix after synthesis, never fed back | not recorded |
| `set_epsm_louder` | no: applied to the mix after synthesis, never fed back | not recorded |
| `set_epsm_rhythm_rom` | no: the samples the drums play; status reads only the timers and BUSY, so no game can see it. The drums' saved state differs, the picture and cycle count do not | not recorded |
| `set_epsm_muted` | no: leaves voices out of what is heard; the chip plays on and saves the same state, and only the resampler's saved audio differs, as with `set_apu_channel_mask` | not recorded |
| Sample rate (`from_rom_with_sample_rate`) | no: output resampling | not recorded |
| SOCD / opposing-direction cancel (frontend) | input cleaning before `set_buttons`, so its result IS the recorded input; replays and remote streams are not cleaned again | nothing to record |
| Run-ahead, rewind capture, frame skip, pacing | no: frontend timeline orchestration | not recorded |
| Breakpoints, tracing, event / access / exec / interrupt logging, pixel / audio / write provenance | no: observability | not recorded |

One caveat the table cannot hold: `Movie::verify` hashes the RGBA framebuffer,
so a custom palette or Vs. palette on the verifier changes the hash without
changing emulation. (Until v3.5.0 there was a second: a movie whose ROM needs
an expansion device replayed with the device's input absent. Format 7 records
it; see "The non-controller inputs" below.)

## ROM file handling

- Drag-and-drop a `.nes` file → load it.
- File menu → Open → native dialog.
- Recent files list (last 10).
- ROMs are *not* copied; the frontend stores absolute paths. (Save states, battery `.sav` files and cheats are keyed by `Nes::rom_sha256`, so moving the ROM doesn't break the save. Since v2.9.8 that hash leaves out the 16-byte iNES header, so a header correction, from the game database or by hand, doesn't break it either. The Vs. System database stays keyed by the whole-file hash, `Nes::image_sha256`. An FDS disk keeps the identity of the image as first loaded: the desktop boots the game's written `.fds.sav` copy through `emu::boot_saved_disk`, which passes the pristine hash to `Nes::set_rom_identity`, so the game's own disk saves never move its slots, cheats, movies, netplay match or per-game keys (v2.9.9, NF-17).)

**Per-game database (nametable-mirroring override).** A CRC32-keyed game
database (vendored from TetaNES, ~2.6k entries) auto-corrects ROMs whose iNES
header carries the wrong mirroring flag: at load the frontend computes the
ROM's CRC32 (over PRG-ROM + CHR-ROM) and, if listed, applies a nametable
mirroring override via `Nes::set_mirroring_override`. The override lives in the
bus's nametable translation (uniform across all mappers, no per-mapper edits),
does not touch mapper-supplied VRAM (4-screen), and is persisted in the
save-state so rollback / restore stay consistent. It is host-side (the core
never consults the database itself) and
`None` by default (the core test suites construct the `Nes` directly and never
consult the database, so the suites stay byte-identical) and deterministic
(same CRC ⇒ same mirroring, so netplay peers agree). A Game Genie code database
is not part of it.

**Header corrections, and when a NES 2.0 header wins (v2.9.8).** The same table
also carries region / mapper / submapper columns, which
`game_db::apply_header_overrides` writes into the header before the core parses
it (v2.3.4 onward; the coverage harness runs the same path). The lookup the load
path uses is `game_db::load_time_entry(crc, header)`: a **user-overlay** entry
applies as written, but a **vendored** row's mapper and submapper are dropped
when the image already has a NES 2.0 header. The vendored table was built for
iNES 1.0 images and records a merely *compatible* mapper for many boards (140 as
66, 150 as 243, 152 as 70, 159 as 16, ...); over the 32 staged NES 2.0 dumps it
rewrote, 10 rendered wrong or blank under the substitute and correctly under
their own header, and none the other way round (*Youkai Club*, whose bank
register at `$6000` mapper 66 does not decode, sat on a blue screen). iNES 1.0
corrections such as Seicross's mapper 185 submapper 4 still apply.

**The database's region (v2.9.8).** A vendored row's region is dropped for a
NES 2.0 header too -- the header states its own region in byte 12 -- and it is
applied to an iNES 1.0 header, which states none the core reads. Until v2.9.8
neither was true: the region column rewrote NES 2.0 byte 12 (forcing
*Funblaster Pak (Australia)*, whose header says PAL, to NTSC), and on iNES 1.0
it wrote byte 9 bit 0, which the header parser ignores by design, so no PAL row
reached any iNES 1.0 game. *Pin Bot (Europe)* (TQROM) ran at NTSC, where its
CHR-RAM upload, sized for the PAL vblank, overran into rendering and garbled the
title; *Sidewinder* (Sachen, "(Asia) (PAL)") froze in its attract mode. A PAL
or Dendy region now reaches the core by rewriting the iNES 1.0 header as the NES
2.0 header of the same board, verified board-for-board before it is used
(`docs/cartridge-format.md` §Region). It is still the one chokepoint: the
desktop's File menu and CLI paths, the browser, the mobile bridge, the
libretro core (both since v2.9.8) and the coverage harness all call
`apply_header_overrides`, and a power cycle re-parses the corrected bytes,
so nothing downstream needs to know the region came from the database. Two
rows are not taken as written: a row titled for both markets -- the nine
`(USA, Europe)` rows, one image sold in both, which the table's two-valued
column had to call PAL -- carries no region, the multi-region reading a NES 2.0
header gives the same image; and Vs. System / PlayChoice-10 carts stay NTSC
(*PlayChoice-10 Baseball* shares its PRG/CHR with the home *Baseball (USA,
Europe)*). The promotion rewrites only the header, and the ROM identity that
names save-state directories and `.sav` files (`Nes::rom_sha256`) leaves the
header out, so it does not rename any game's saves.

**One correction path for every platform (v2.9.8).** The two stages are two
functions in `rustynes-gamedb`, and every platform calls both, in this order:
`correct_rom(&mut bytes)` rewrites the header (the lookup above, then
`apply_header_overrides`) and returns the header-excluded CRC32; the console is
built from the corrected bytes; `correct_console(&mut nes, crc)` applies the
mirroring override, only on a board whose mirroring is hardwired (ADR 0031), and
not on a Vs. System, which always has four screens (v3.8.0). The vendored table
never gives four screens; the player's own entry or `<rom>.json` may, on any
board without nametable memory of its own (`set_player_mirroring`; ADR 0031,
addendum). The
callers are the desktop's File-menu and CLI paths (through
`apply_game_db_header_overrides` / `apply_game_db`), both browser builds, the
Android / iOS bridge (`rustynes-mobile`'s `build_console`), the libretro core
(`build_cartridge`) and the coverage harness. Until v2.9.8 the mobile bridge and
the libretro core called neither, so Android, iOS and RetroArch ran every image
with its dump's header; the `wasm-canvas` embed called the first stage only.
A Vs. `DualSystem` cabinet gets the mirroring stage on both of its consoles
(until v2.9.8, on no platform). The desktop's editable user overlay and its
per-game `<rom>.json` overlay stay desktop-only second stages; the other
platforms read the vendored table alone.

**Per-game `<rom>.json` config overlay (v1.7.0 "Forge" Workstream H4).** Layered
on the v1.2.0 game-DB, a small frontend-only overlay lets a single ROM carry its
own settings (the Mesen2 "per-game config" idea). On load — after the
header-excluded CRC32 is known — the frontend resolves a `<rom>.json` from two
places: a **config-dir overlay** (`<data-dir>/per-game/<CRC8>.json`, written by
the editor) and a **sibling** `<rom-stem>.json` next to the ROM; the config-dir
overlay **wins** (mirroring the game-DB user-overlay precedence). The schema
(`per_game::PerGameConfig`) is all-`#[serde(default)]`/`Option`: an `overrides`
block (region / mapper / submapper / mirroring — applied through the *same*
`apply_header_overrides` + `set_mirroring_override` paths the game-DB uses, so
they stack on the game-DB corrections), a Vs. `dip_switches` byte (applied via
`Nes::set_vs_dip`), reserved `video`/`audio`/`input` blocks (round-tripped, not
yet consumed), and free-form `notes`. An absent or inert file applies nothing,
so the default load path is **byte-identical** to today; the deterministic core
and the test harness never read it (the firewall), and because both netplay peers
resolve the overlay from the shared ROM CRC (the same file or none) and the
resolved mirroring/DIP live in the save-state, rollback stays consistent — the
same contract as the game-DB. Edited from **Tools → ROM Database**: the editor's
DIP-switch section (shown for Vs. System carts) exposes the 8 DIP bits with
numbered switches, applies edits live via `set_vs_dip`, and persists them to the
config-dir overlay (atomic temp-file + rename). That edit
(`per_game::edit_overlay`) starts from what the file holds, keys this version does
not know included, and deletes the file only when nothing at all is left in it; a
file that does not parse is refused and left as it is. Until v3.8.2 a file was
deleted once it had no overrides and no DIP, with any shader choice, notes and
reserved blocks in it. See [ADR 0019](adr/0019-per-game-config-overlay.md) for the
precedence/firewall decision.

## Lua Script console (`scripting` feature, native-only)

When built with the off-by-default, native-only `scripting` feature,
**Debug → Lua Script** opens a console that loads / reloads / stops a `.lua`
file and shows its log, errors, and `onFrame` callback count. The
`rustynes-script` crate embeds sandboxed **Lua 5.4** (vendored `mlua`) and is
host-driven: the frontend pumps it once per redraw under the emu lock with the
live `Nes`, script overlay draws (`drawText` / `drawRect` / `drawPixel`) render
through the egui pass, and control commands (`pause` / `saveState` /
`loadState` / `setInput`) apply via the existing pause / save-state path.
State-mutating script writes (`emu.write`) are gated off during netplay, TAS
replay/record, and RA-hardcore (the cheat-path policy). Because the feature is
off by default, the shipped / wasm / `no_std` builds are byte-identical. The
full `emu` API (memory access, CPU state, `onFrame` / `onExec` / `onRead` /
`onWrite` callbacks, control, and overlay draw) is documented in
[scripting.md](scripting.md); `examples/scripts/` ships `hud.lua` and
`ram_watch.lua`.

The sandbox's limits, and the audits that set them, are listed in
[scripting.md](scripting.md): a per-frame instruction budget that no catcher
can swallow (SEC-03), a 64 MiB Lua heap (SEC-02), and, from v2.9.0, no `__gc`
finalizers (re-audit NF-01), because Lua runs a finalizer with the budget hook
switched off, under the emulator lock, and again on **Stop** when the engine is
dropped; and pattern matching charged to the same budget (re-audit NF-02),
because Lua's C matcher backtracks with no VM instruction for the hook to see;
and a bound on every string a script copies into host memory (overlay text,
`comm.*` payloads and queue, the MMF map, `userdata.*`), which the Lua heap
limit does not reach (re-audit NF-03). With `script-ipc`, **Stop** also drops
the IPC host, cancelling the stopped script's `comm.*` backlog, and the host's
bounded queue never blocks the frame thread (re-audit NF-08). These limits
are the native (mlua) backend's. The experimental wasm backend (piccolo,
`script-wasm`) shares the fuel budget and the host-queue caps but has **no heap
limit**: SEC-02 does not cover it, because piccolo's arena offers no way to
refuse an allocation (re-audit NF-09; the detail is in
[scripting.md](scripting.md) and `piccolo_backend.rs`).

The console has no debugger, and nothing in it changed in v3.7.4: it builds
its engine with `ScriptEngine::new`. Breakpoints, stepping and variables for
a Lua script are the `rustynes-dap` adapter's, which runs the script beside
the ROM as a second DAP thread (`DB-4`; [dap-debugger.md](dap-debugger.md#lua-scripts-thread-2),
[scripting.md](scripting.md)).

## In-app Documentation (v1.5.0 "Lens" Workstream I10, native; overhauled in v1.7.0 beta.5 #53)

**Help -> Documentation** opens a searchable egui manual
(`debugger/doc_panel.rs`) that reuses the SAME structured help-topic registry as
the `rustynes help` CLI / ratatui TUI (`cli::HELP_TOPICS`), so the terminal help
and the GUI manual cannot drift. A left topic **tree** (with a `/`-style search
box filtering by title or body) selects between: the shared CLI topics
(controls / hotkeys / gamepad / features / mappers / config / scripting /
netplay), GUI-only topics authored in the panel (menu map; debugger & devtools;
settings; TAS & movies; Lua scripting & automation) — each of which may expose
**navigable sub-pages** — an **About** card (version / license / author /
accuracy / features / links), and a **per-release CHANGELOG** browser (the
embedded `CHANGELOG.md` split by its `## [version]` headings). Native-only (the
topic registry lives in the native-only `cli` module); the window reads no
`nes`, so it renders in the always-on tool-panel path. Frontend + output-only —
no determinism surface.

**v1.7.0 "Forge" beta.5 (#53) — pane overhaul.** Four long-standing defects
fixed: (1) **word-wrap** — bodies render through `render_body`, which wraps every
paragraph to the pane width (the old `ui.monospace(body)` overflowed the
viewport); (2) **sub-level navigation** — GUI topics now carry child pages
(`GuiTopic::children`, e.g. one per chip inspector under "Debugger & devtools",
the TAStudio editor under "TAS & movies"), the sidebar renders the tree, and
every node resolves to content instead of returning nothing; (3) **colorization**
— headings (with their `===`/`---` underline consumed), indented "code"/detail
lines, and bullets are tinted for readability; (4) **intra-doc hyperlinks** — a
`[[id]]` / `[[label|id]]` token in any body becomes a clickable link that
navigates to another doc page (resolved by `resolve_link` against the shared
topic ids, GUI topic ids, and sub-page ids), with breadcrumb back-links on
sub-pages. The content was also expanded to cover the full v1.7.0 feature set
(TAStudio, A/V recording, HD-Pack Builder, IPC/automation, the consolidated
Input Display, the new debugger depth, and the removed toolbar HUD / repurposed
backtick).

## RetroAchievements (native, `retroachievements` feature)

The native build drives `rc_client` (vendored rcheevos, `rustynes-cheevos`)
through the shared `rustynes-ra` session; the mobile bridge drives the same
session. The browser build is casual-only and separate
([`cheevos-browser.md`](cheevos-browser.md)).

### Transport and offline unlocks (v3.4.0)

RA requires that "unlocks created while offline must be securely cached and
sync to RetroAchievements when connectivity returns" ([Hardcore Compliance
Requirements](https://docs.retroachievements.org/general/hardcore-compliance-requirements.html),
section A). `rc_client` owns that queue: an award or leaderboard submission
whose server call fails RETRYABLY is rescheduled and re-sent from
`rc_client_do_frame` / `rc_client_idle` (at once, then 1 s, 2 s, 4 s ... up to
120 s), with `RC_CLIENT_EVENT_DISCONNECTED` while something is pending and
`RC_CLIENT_EVENT_RECONNECTED` when it has all gone through (the HUD toasts
"Server disconnected" / "Server reconnected"). RustyNES does not duplicate it.

- The HTTP worker (`rustynes-cheevos/src/http.rs`) reports a transport failure
  (no network, DNS, TLS, refused, timeout) as
  `RC_API_SERVER_RESPONSE_RETRYABLE_CLIENT_ERROR` with the error text as the
  body. Until v3.4.0 it reported the NON-retryable status with an empty body,
  so an unlock earned offline raised a "server error" toast and was dropped.
- The worker performs its exchange through a `Fetch` closure: `ureq` in the
  shipped build, a scripted fake RA server in
  `client::tests::an_unlock_earned_offline_is_sent_when_the_network_returns`,
  which fails the first two award calls and asserts the third is sent, with
  Disconnected before Reconnected and no server error.
- The queue is in memory. An unlock still pending when the program exits is
  lost; `rc_client` offers no persistent queue, and persisting the requests
  ourselves would mean writing the user's API token and a signed award request
  to disk and replaying it outside `rc_client`'s bookkeeping. That is left as a
  question for RA review (`docs/ra-integration-request.md`) rather than built.
- v3.4.0 also turns `rc_client`'s background memory reads off
  (`rc_client_set_allow_background_memory_reads(0)`). When a game's data
  arrives, rcheevos validates every address its achievements read through the
  read callback; by default it does so inside the server-response callback,
  which runs in `poll_http_completions`, where no read closure is installed.
  Every read failed, so every achievement was marked unsupported (state 3,
  DISABLED) at load and nothing could ever unlock natively. The validation now
  runs in the next `idle` / `do_frame`, against the live emulator. The same
  end-to-end test caught it (its achievement loaded DISABLED).
- v3.8.2: what comes back from the server, and the progress sidecar file, are
  handed to rcheevos with their true lengths. A reply with no body (a proxy's
  502, a dropped connection) crashed the process, and a truncated sidecar was
  read past its end. `crates/rustynes-cheevos/src/regressions.rs` pins both.

### Hardcore mode (v3.4.0 audit, `T-RA-HARDCORE`)

**When it is in force (v3.8.2).** Hardcore protects unlocks, so it needs a login.
The setting (`[retroachievements] hardcore`, on by default) says that the player
wants it; the gates below ask `RaSession::hardcore_blocks`:

| login | hardcore, if wanted |
| --- | --- |
| none | off: save states, rewind, cheats and ghost races work |
| under way with the saved token | on, from before the first frame, so success restarts nothing |
| under way with a typed password, or in a game that was begun without hardcore | off: only a login that has succeeded may cost a running game |
| under way again | the same account: as it was; another one: off, for it is a log out and a log in |
| done | on, after a restart of the running game |
| done, but the game cannot be restarted now | off until the next power-on (below) |
| done, the server out of reach | on: the login stands and unlocks are queued |
| refused, expired, or unanswered for 30 seconds (the request's timeout; 35 if the request itself is lost) | off, and the player is told |
| ended with "Log out" | off |

`hardcore_blocks` is rcheevos' own flag, which it reads for every unlock it
reports. While the gates are open an unlock is therefore a casual one. Only
`RaSession::start_hardcore` sets it, and only `App::start_ra_hardcore_if_due` calls
that with a game running: it stops a script, lifts slowdown,
power-cycles the game (battery and disk saves are kept)
and says so on the status line and among the unlock notices. It is asked at a login,
at the panel's switch and at a Power Cycle. A game that is being opened has nothing to
reset: `App::start_ra_hardcore_with_new_game` sets the flag while it is installed,
under the lock, and nothing is said about a restart.

Whenever hardcore begins or ends, `App::publish_ra_hardcore` tells the windows and the
emulation thread before the console is changed on account of it. The thread may take
its next turn as soon as the console is let go; on the old answer that would be a
first hardcore frame with cheats, or one that clears the Game Genie codes just given
back. While a movie, a `TAStudio` project or a netplay session has the console, the
codes wait: they change the program, so the movie would not replay and the peer would
part from the other. So does a change made in the Cheats window meanwhile, which says
so; until v3.8.2 it reached the console in the middle of the session, on one side only.
`App::give_back_genie_codes`, asked at every turn of the event loop, applies them once
the console is free, paused or not. The bridge does the same before every frame and
where a session ends (`settle_codes`), and lists the codes that will be on.

The restart would destroy a movie being recorded or played, a ghost race, a netplay
session, a `TAStudio` project or unsaved ROM edits. Then it is not done: the game goes on as a
casual one, the player is told, and hardcore starts at the next Power Cycle or
game. A Power Cycle ends neither a `TAStudio` session nor ROM edits, so for those the
notice says what does. The console's Reset does not start it, since it keeps RAM. The achievements
window says under the tick box why hardcore is not on.

A login is polled between frames, and since v3.8.2 also while the game is paused or
there is none. A login that fails now ends: until v3.8.2 the window went on
showing "Logging in..." for good, because the error was expected as an event that
rcheevos does not raise for a login.

rcheevos has one login state, so an answer that comes after its login was given up
(it took too long, or the player logged out) would be taken for the next login's.
`RaClient::logout` therefore fails a login still under way at once, and the transport
drops the late answer. A login that fails also unloads the game's achievements, and so
does one with another account. The desktop loads them after every login. The phone apps
ask once per game, so there the bridge keeps the game and asks again itself
(`settle_ra`).

Until v3.8.2 the setting alone was the rule, so a player who had never logged in
could not load a state. Tests: `rustynes_ra::tests` (the session against a scripted
server, `fake_server.rs`) and `app::hardcore_tests` (what is refused, what restarts
the game, and that no unlock of a game that was casual since its last reset is sent
as a hardcore one).

The rule is one table, `crates/rustynes-ra/src/hardcore.rs`
(`rustynes_ra::hardcore`; the frontend includes the same file by path as
`session_policy::hardcore`, so a build without the `retroachievements` feature
compiles the gates and refuses nothing). Each decision cites RA's [Hardcore
Compliance Requirements](https://docs.retroachievements.org/general/hardcore-compliance-requirements.html)
(section B), the [FAQ](https://docs.retroachievements.org/general/faq.html) or
the [`rc_client` integration guide](https://github.com/RetroAchievements/rcheevos/wiki/rc_client-integration).
`session_policy::hardcore::tests::every_feature_matches_the_ra_table` pins the
table row by row. Desktop enforcement:

| feature | refused where | test that fails if the block is removed |
| --- | --- | --- |
| state load (every route) | `refuse_timeline_action(LoadState)` at each dispatch site (`session_policy::refusal`) | `session_policy::tests::hardcore_refuses_a_load_only`; `app::tests::every_timeline_action_route_asks_the_session_policy` |
| Game Genie codes | `EmuCore::produce_one_frame`, after the movie hook and before the frame: the core's code list is emptied (the panel and cheat file keep it; switching hardcore off re-applies it). After the hook because a recording re-applies the options it captured, codes included, every frame; a recording started in hardcore (`handle_movie_record_toggle`, `handle_movie_branch`) is started without codes, since a Reset or Power Cycle re-applies the panel's list between frames | `emu::tests::hardcore_runs_the_frame_without_game_genie_codes`; `emu::tests::hardcore_runs_a_recording_frame_without_its_captured_codes`; `app::tests::every_hardcore_start_site_asks_the_one_rule` |
| raw RAM cheats | `EmuCore::produce_one_frame`, after the frame | `emu::tests::hardcore_applies_no_raw_ram_cheat` |
| rewind | `App` folds the gesture, and `EmuCore::produce_one_frame` refuses it where it runs | `emu::tests::hardcore_refuses_a_held_rewind` |
| slowdown (< 100%) | `EmuCore::effective_frame_duration` paces it at 100% (every pacing site reads it); `App::set_speed` refuses it | `emu::tests::hardcore_paces_slowdown_at_full_speed_and_keeps_fast_forward`; `app::tests::every_hardcore_start_site_asks_the_one_rule` |
| frame advance | `App::request_frame_advance` | `app::tests::every_hardcore_start_site_asks_the_one_rule` |
| memory pokes (debugger writeback) | `EmuCore::produce_one_frame` drops the queue | `emu::tests::debug_poke_is_gated_by_writes_locked` (its hardcore case) |
| memory viewer / Memory Compare, the debugger inspectors, provenance / HD-pixel inspectors, Cheats, `TAStudio`, `BasicBot`, latency oracle, atlas, divergence | `DebuggerOverlay::close_hardcore_forbidden_panels`, the first statement of both panel dispatches | `debugger::tests::hardcore_closes_the_debugger_memory_cheat_and_tas_windows_first` |
| Lua scripting | `App::load_script_from_path` refuses; `App::stop_script_for_hardcore` stops a running script at the top of `pump_scripts` | `app::tests::every_hardcore_start_site_asks_the_one_rule` |
| movie playback / import | `App::handle_movie_play_toggle` and `handle_movie_import` refuse; `EmuCore::produce_one_frame` stops a playing movie | `emu::tests::hardcore_stops_movie_playback_and_keeps_a_recording`; the start-site shape test |
| saved achievement progress (`ra-progress/*.rap`) | `RaSession::begin_load_game` / `start_hardcore` drop it | `rustynes_ra::tests::hardcore_never_restores_saved_progress` |
| switching hardcore ON mid-session | `App::set_ra_hardcore`: refused while the reset would destroy something (above); then `start_ra_hardcore_if_due` power-cycles a running game (`do_power_cycle` ends in `rc_client_reset`, which re-enables processing) | `app::hardcore_tests`; `app::tests::switching_hardcore_on_power_cycles_a_running_game`; `rustynes_ra::tests::start_hardcore_reports_only_the_switch_on` |

The mobile bridge (`rustynes-mobile`) enforces the same table:
`load_state`, `cheat_add_genie`, `load_script` and `movie_play` return
`HardcoreBlocked`; `poke_ram` is a no-op and `peek_byte`, `debug_read_memory`,
`debug_disassemble` and `debug_cpu_state` return nothing (keeping the generated
Kotlin / Swift signatures); every tick first stops playback, removes Game Genie
codes and unloads a script (`enforce_hardcore`), and removes the codes again
after the movie hook, which re-applies a recording's captured options
(`drop_hardcore_codes`; a recording started in hardcore captures none).
When hardcore is in force follows the table above, through the bridge's own
`start_ra_hardcore_if_due`: `ra_init(true)` and `ra_set_hardcore(true)` say that it
is wanted; `ra_login_token` (a saved login) starts it in a game that has only just been
opened, `power_cycle` and `load_rom` start it with the console they power on, and a
login's success starts it in a game that has been played, power-cycling the console.
The bridge knows the difference by where the console is on its timeline. For a player who is logged in the
switch is refused while a movie or netplay owns the timeline. Both calls return
whether hardcore is wanted afterwards, and both apps
reconcile their stored toggle with that value (Android's `MainActivity`, iOS's
`RetroAchievementsModel`), so a refused switch shows casual; `ra_hardcore` says
whether it is in force. When it ends, the Game Genie codes it removed come back.
The bridge polls RA in its frames only, so on a phone a login under way waits while
the game is paused. rcheevos' `Reset` request,
which the bridge answered with a soft reset and no `rc_client_reset` (so
achievement processing stayed suspended after the player switched hardcore
on), now does the same power cycle. Tests:
`hardcore_refuses_cheats_scripts_playback_and_memory_tools`,
`hardcore_tears_down_running_features_on_the_next_frame`,
`switching_hardcore_on_power_cycles_and_waits_for_a_recording`,
`creating_a_hardcore_session_obeys_the_switch_rule`,
`hardcore_runs_a_recording_frame_without_its_captured_codes` (and the
v1.8.6 `hardcore_blocks_load_state_only`), and since v3.8.2
`a_saved_login_is_hardcore_until_it_fails`,
`a_typed_login_starts_hardcore_with_a_restart`,
`only_an_accepted_login_restarts_a_game_that_was_played`,
`another_account_starts_the_game_again` and
`a_disk_save_survives_the_restart_into_hardcore`. Outside Rust's reach, the host apps
were searched for the rest (2026-10-16): neither app has a slowdown or a
frame-advance control, except the iOS debugger's "Step", which advances one
frame through the bridge's `step_frame` (the ordinary per-frame tick, which
the bridge cannot refuse without stopping the game). So the iOS app refuses
the debugger sheet when `raHardcore()` is set (`GameView`'s `onDebugger`) and
skips the step if hardcore is switched on while the sheet is open
(`DebuggerView`); that Swift is compiled only by the `ios` CI job. Android has
no debugger. Android's auto-resume of the on-background state goes through
`load_state`, so in hardcore it is refused and the game starts from power-on.
RA asks a resumed session to drop to casual instead; refusing the resume keeps
hardcore honest but differs from the letter, which was left to the maintainer as
`T-RA-HARDCORE-RESUME`. **Decided 2026-11-08: keep the refusal.** v3.7.0 found
that the refusal was not where this paragraph put it: the RA session is created
after the controller is prepared, so `load_state` succeeded and the hardcore
switch then power-cycled the console. The app now refuses the auto-resume itself
when hardcore is on and there is a saved login (`AutoResume.decide`, under JVM test;
until v3.8.2 RA being on was enough) and says
in one line why the game started from power-on (`docs/android.md`, "The mobile
extras").

Allowed in hardcore: saving a state, recording a movie, fast forward, reset and
power cycle, run-ahead and netplay (RA lists neither), and pausing, which
`rc_client_can_pause` throttles. Switching hardcore OFF mid-session is allowed.
When a game is identified a toast says "Hardcore mode" or "Casual mode" (RA
section E), and the status bar keeps its HARDCORE marker. Leaderboards and rich
presence have no off switch. The browser build is casual-only.

The App-level rows are source-shape tests: `App` needs a window and the
emulation thread, so they pin that each start site asks the rule before it
acts, and the behaviour behind them is tested in `EmuCore`, `RaSession` and the
table. Each block was shown to fail its test by a value mutation (the v3.4.0
branch's commit messages list them).

### User-Agent

RA's format (compliance requirements, section C; the `rc_client` guide's
"User-Agent Header") is `EmulatorName/v1.0.0 (OSName 10.0) core_name/v0.5.0`:
a required unique product token with a numeric incrementing version, an
optional system clause, optional extensions. RustyNES sends
`RustyNES/<crate version> (<OS> <arch>) rcheevos/<rcheevos version>`, for
example `RustyNES/3.4.0 (Linux x86_64) rcheevos/12.5.0`; the OS and architecture
come from the build target (the OS version is not known at compile time), the
rcheevos version from the vendored `rc_version.h`. Two tests in `http.rs` pin
the leading `RustyNES/` token and the three-segment shape. An unrecognized
client has its hardcore unlocks recorded as casual until RA validates it.

## Shipped / open

All of the original open questions are resolved in v1.0.0:

- **WebAssembly target** — shipped (`wasm-winit` full winit+wgpu+egui build +
  `wasm-canvas` lightweight embed). The Web Audio user-gesture requirement is
  handled by arming `AudioContext` at the file-picker gesture.
- **CRT / NTSC shaders** — wgpu post-passes, toggleable in Settings → Display
  (render priority CRT > true-NTSC > simplified blur > plain blit):
  - A simplified Blargg-style blur (`ntsc.rs`, `ntsc_filter = "composite"`/`"rgb"`).
  - A CRT / scanline + aperture-grille pass (`crt.rs`, `crt_filter`).
  - The **true composite NES_NTSC filter** (`ntsc_bisqwit.rs`,
    `ntsc_filter = "composite-rt"`, T-110-A1): a faithful Bisqwit `nes_ntsc` port
    that samples the PPU's `R16Uint` palette-index framebuffer + per-frame phase
    (the core's `index_framebuffer()` / `ntsc_phase()` outputs), reconstructs the
    composite signal, and demodulates it per fragment with a windowed Y/I/Q filter
    for genuine dot-crawl / fringing artifacts. The index buffer is uploaded only
    while the filter is active; all tables are baked into the WGSL (WebGL2-safe, no
    storage buffers). Frontend-only — no core / determinism impact.
  - **Composable shader stack (v1.2.0 C2, ADR 0013).** Settings → **Shaders** →
    "Shader stack" builds an ordered, parameterized list of post-passes (the
    ping-pong executor in `shader_pass.rs`). An empty / all-disabled stack falls
    through to the byte-identical direct blit. Each built-in pass declares its
    knobs with RetroArch-style `#pragma parameter` headers, parsed into generic
    egui sliders; per-pass overrides + a named preset bank persist in the config.

    **v1.6.0 "Studio" Workstream I — shader/filter ecosystem** adds three RGBA
    built-in passes to the stack (all output-only, so AccuracyCoin / no_std /
    wasm stay byte-identical with them off):
    - **`lmp88959`** (`ntsc_lmp88959.rs`, I1) — an LMP88959-style composite
      NTSC/PAL look (encode-then-demodulate per output texel: chroma bleed, dot
      crawl, edge fringing). Unlike the index-only Bisqwit `composite-rt` pass it
      samples the **RGBA framebuffer**, so it can sit anywhere in the stack. Knobs:
      `saturation`, `sharpness`, `tint`, `phase`, `pal`.
    - **`hqx`** / **`xbrz`** (`upscale.rs`, I2) — hqNx- and xBRZ-style
      edge-directed pixel-art smoothers (single-pass GPU adaptations of the
      hqx / xBR edge-blend kernels), each with a `strength` knob.
    - **Constrained RetroArch preset import** (`slang_preset.rs`, I3) — Settings →
      Shaders → "Import .slangp / .cgp" parses a RetroArch preset and maps the
      well-known shader filename stems (`crt-*`, `*ntsc*`/`*composite*`,
      `*hqx*`/`*hq2x*`, `*xbr*`/`*xbrz*`) onto the built-in passes, carrying over
      matching parameter overrides. It is **not** a GLSL/Slang → WGSL transpiler
      (ADR 0013 keeps source translation out of scope): passes with no built-in
      equivalent are reported as **unsupported** (not silently dropped), and the
      import status shows the mapped/unsupported counts. Visual output of every
      shader pass is maintainer-manual-verified (it can't be headless-checked);
      the parsers, stack wiring, and WGSL parse+validate are unit-tested.
- **Movie recording (TAS)** — shipped (`.rnm` record/play/branch).
- **Netplay** — shipped (rollback netcode, 2-4 players, native UDP + browser
  WebRTC), enabled by the deterministic core.

The **Android** frontend shipped across the v1.8.x line (a Jetpack Compose shell
over the shared `rustynes-mobile` UniFFI bridge + the `rustynes-android` JNI
glue), and the **iOS/iPadOS** frontend in the v1.9.x line over the same bridge
([`ios.md`](ios.md)). The v2.0.0 "Timebase" one-clock rewrite shipped too
([`scheduler.md`](scheduler.md)). Open work is tracked in `to-dos/ROADMAP.md`.
(Until v3.8.0 this paragraph still listed the iOS app and the v2.0.0 rewrite as
future work.)
