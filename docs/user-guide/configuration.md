# Configuration

RustyNES reads a single TOML file on startup. Missing keys fall back
to documented defaults, in every table since v3.8.2, except in an entry of
your own that means nothing without them (a saved palette, a latency
measurement; [below](#reload-behavior)); a missing file is
treated as "all defaults". A
parse error logs a warning to stderr and the in-process config falls
back to defaults — your save data is unaffected.

## Where the file lives

See [File locations](./file-locations.md) for the per-OS path. On Linux
it's typically `~/.config/rustynes/config.toml`.

The file is **read** at startup and **written** whenever you change a
setting from inside the emulator (the Settings window, the View and Emulation
menus, a rebind in the Input panel; see [Controls](./controls.md)), open a ROM
(updating the recent list), or dismiss the first-run Welcome modal. You can
also edit it by hand.

## Main keys with defaults

The keys most people edit, each set to its default. More sections and keys
(turbo, expansion devices, the shader stack, palettes, the equalizer, and the
feature sections [below](#feature-sections-native-only)) take their defaults
too until something is changed:

```toml
[input]
run_ahead = 1     # speculative frames to hide input lag (0..=3)
four_score = false  # enable the Four Score 4-player adapter

[input.player1]
up = "ArrowUp"
down = "ArrowDown"
left = "ArrowLeft"
right = "ArrowRight"
a = "KeyZ"
b = "KeyX"
select = "ShiftRight"
start = "Enter"

[input.player2]
up = "KeyW"
down = "KeyS"
left = "KeyA"
right = "KeyD"
a = "KeyQ"
b = "KeyE"
select = "KeyR"
start = "KeyP"

[input.gamepad1]
up = "DPadUp"
down = "DPadDown"
left = "DPadLeft"
right = "DPadRight"
a = "South"
b = "West"
select = "Select"
start = "Start"
axis_deadzone = 0.5

[input.gamepad2]
up = "DPadUp"
down = "DPadDown"
left = "DPadLeft"
right = "DPadRight"
a = "South"
b = "West"
select = "Select"
start = "Start"
axis_deadzone = 0.5

[input.system]
pause = "Space"
quit = "Escape"
save_state = "F1"
load_state = "F4"
rewind = "F5"
reset = "F2"
power_cycle = "F3"
debug_overlay = "Backquote"
open_rom = "F12"
movie_record = "F6"
movie_play = "F7"
movie_branch = "F8"
disk_swap = "F9"
insert_coin = "F10"
race_restart = "BracketLeft"
race_ghost_off = "BracketRight"
fullscreen = "F11"
toggle_menu_bar = "KeyM"
fast_forward = "Tab"
frame_advance = "Backslash"
speed_up = "Equal"
speed_down = "Minus"
speed_reset = "Digit0"

[rewind]
enabled = true
memory_mib = 32
max_seconds = 60
keyframe_period = 60

[graphics]
present_mode = "Mailbox"
ntsc_filter = "off"
hide_overscan = false

[audio]
sample_rate = 44100
latency_ms = 60
drc = true
volume = 1.0
muted = false
channel_mask = 63

[ui]
theme = "dark"                    # "light" | "dark" | "system" | "high-contrast" | "colorblind"
pixel_aspect_correction = false   # 8:7 NES-native pixel aspect
show_fps = true                   # FPS readout in the status bar
show_lag_frames = false           # lag-frame counter beside the FPS readout
pause_on_focus_loss = false       # auto-pause when the window loses focus
zoom_factor = 1.0                 # UI scale (0.5..=3.0); the NES image is unaffected
locale = "english"                # "english" | "spanish"

[race]
online = false     # use the hosted challenge service (ghost racing, v3.8.0)
display_name = ""  # shown beside the results you send
clock = true       # show the time of a race over the picture (v3.8.2)
ghost_strength = 50   # how much of the ghost is seen, 10 to 100 (v3.8.2)
ghost_tint = "none"   # "none" | "red" | "green" | "blue" | "white" (v3.8.2)

[emulation]
dmc_unexpected_reload = false  # Late 2A03: repeated sample fetch (v3.8.0)
mmc5a = false                  # run mapper 5 games on the MMC5A (v3.8.0)

[recent_roms]
paths = []        # most-recently-opened ROM paths, newest first
max_entries = 10  # how many entries the File -> Recent list keeps

welcome_shown = false  # set to true after the first-run Welcome modal is dismissed
```

Every section is independently `#[serde(default)]`-d, so a file
containing only `[graphics]` and `ntsc_filter = "composite"` is perfectly
valid — the rest fills in from defaults.

## Section reference

### `[input.player1]` and `[input.player2]`

Eight string-typed fields each: `up`, `down`, `left`, `right`, `a`, `b`,
`select`, `start`. Each value is a `winit::keyboard::KeyCode` name. See
[Controls](./controls.md) for the table of accepted names.

Player 2 input is fully wired to the emulator core (the second controller
on `$4017`).

### `[input.gamepad1]` and `[input.gamepad2]`

Eight string-typed fields each (`up`, `down`, `left`, `right`, `a`, `b`,
`select`, `start`), where each value is a `gilrs::Button` name (e.g.
`"South"`, `"West"`, `"DPadUp"`, `"Start"`, `"Select"`), plus a numeric
`axis_deadzone` (0.0..=1.0, default `0.5`) controlling how far the left
analog stick must deflect before it counts as a D-pad press. The default
is the Xbox-style layout in [Controls](./controls.md#gamepads). The first
physical pad your OS reports drives Player 1; a second distinct pad drives
Player 2. Gamepads are native-only (no `gilrs` on the web build). Both
sections are `#[serde(default)]`, so a config without them loads unchanged
with the default layout.

### Players 3 & 4 + Four Score

`[input.player3]` / `[input.player4]` (keyboard) and `[input.gamepad3]` /
`[input.gamepad4]` (gamepad) mirror the Players 1/2 sections above, and a
top-level `four_score` key in the `[input]` table (default `false`) enables the
Four Score 4-player adapter. All are `#[serde(default)]`, so a config without
them loads unchanged. Defaults + the in-app toggle are described under
[Controls → Players 3 and 4](./controls.md#players-3-and-4-four-score).

### `[input] run_ahead`

A top-level `run_ahead` key in the `[input]` table (default `1`, range
`0..=3`) sets the run-ahead depth — how many frames the emulator
speculatively runs and discards each frame to hide a game's own internal
input lag. Pick it live from **Emulation → Run-Ahead ▸** (the value
persists). `0` disables run-ahead; higher values cost more CPU. Run-ahead
is automatically suspended during netplay, movie recording and playback, and rewind.
The browser version has no run-ahead: it would run each frame at least twice, and a
page has no time for that.

### `[input.system]`

String-typed fields, each a single key bound to one system action. Every
field is `#[serde(default)]`, so an older config missing some binds loads
unchanged and fills the new ones in:

| Field | Default | Action |
|-------|---------|--------|
| `pause` | `Space` | Pause / resume emulation (disabled during a netplay session) |
| `quit` | `Escape` | Close the window (or leave fullscreen first) |
| `save_state` | `F1` | Save to the active slot of the current ROM |
| `load_state` | `F4` | Load the active slot |
| `rewind` | `F5` | Hold to walk backwards through the rewind ring |
| `reset` | `F2` | Warm reset |
| `power_cycle` | `F3` | Cold boot |
| `debug_overlay` | `Backquote` | Toggle the status-bar RetroAchievements read-out between its short and long form. The name is historical: the key toggled the debugger overlay until v1.7.0 |
| `open_rom` | `F12` | Open the ROM file picker |
| `movie_record` | `F6` | Toggle TAS movie recording |
| `movie_play` | `F7` | Toggle TAS movie playback |
| `movie_branch` | `F8` | Branch the current run into a new recording |
| `disk_swap` | `F9` | Cycle the FDS disk side (FDS games only) |
| `insert_coin` | `F10` | Insert a Vs. System coin (Vs. games only) |
| `race_restart` | `[` (`BracketLeft`) | Restart the ghost race, while it runs and right after it (v3.8.2) |
| `race_ghost_off` | `]` (`BracketRight`) | Turn the ghost off (v3.8.2) |
| `fullscreen` | `F11` | Toggle borderless fullscreen (native only) |
| `toggle_menu_bar` | `KeyM` | Show / hide the menu bar |
| `fast_forward` | `Tab` | Hold to run the emulator unthrottled (audio muted) |
| `frame_advance` | `Backslash` | Press to step one frame (for use while paused) |
| `speed_up` | `Equal` | Step up to the next emulation-speed preset |
| `speed_down` | `Minus` | Step down to the previous emulation-speed preset |
| `speed_reset` | `Digit0` | Reset the emulation speed to 100% |

The emulation speed these keys step through is **transient** — it always
launches at 100% and is not persisted to `config.toml`.

### `[rewind]`

```toml
[rewind]
enabled = true        # default
memory_mib = 32       # default — memory the rewind history may use, in MiB
max_seconds = 60      # kept for older versions; memory_mib decides
keyframe_period = 60  # default — frames per LZ4 keyframe (rest are XOR deltas)
```

| Field | Type | Default | Notes |
|-------|------|---------|-------|
| `enabled` | bool | `true` | Set to `false` to disable rewind capture at startup |
| `memory_mib` | u32 | `32` | Memory the rewind history may use, 1 to 256 MiB. How long it lasts depends on the game: 32 MiB held about 6 to 24 minutes over 31 games, typically 13 (an estimate, not a promise) |
| `max_seconds` | u32 | `60` | Before v3.8.2 this set the same memory budget under a wrong name: 32 MiB for every value from 3 up, 11.7 MiB for 1 and 23.4 MiB for 2. A file without `memory_mib` keeps the budget it had. The key stays in the file because older versions need it |
| `keyframe_period` | u32 | `60` | How often a full LZ4-compressed keyframe is stored (1/sec at NTSC). Smaller = faster step-back, more memory |

Disabling rewind reclaims the memory the ring would have used and skips
the per-frame snapshot cost. Save states (F1 / F4) work either way; they
are independent of the rewind ring.

### `[graphics]`

```toml
[graphics]
present_mode = "Mailbox"  # default
ntsc_filter = "off"       # default
hide_overscan = false     # default
```

| Field | Type | Default | Accepted values | Notes |
|-------|------|---------|-----------------|-------|
| `present_mode` | string | `"Mailbox"` | `"Fifo"`, `"Mailbox"` | `"Mailbox"` lets the wall-clock frame pacer own timing (avoids the vsync double-pacing beat); falls back to `"Fifo"` automatically when the backend doesn't advertise Mailbox |
| `ntsc_filter` | string | `"off"` | `"off"`, `"composite"`, `"rgb"`, `"composite-rt"` | `"composite"` / `"rgb"` run the fast inline pass; `"composite-rt"` runs the real-time NTSC filter (see below) |
| `hide_overscan` | bool | `false` | `true`, `false` | Crop the top and bottom 8 NES scanlines (the overscan area a CRT hid). Off by default = the full 256x240 image. Toggle live with **View → Hide Overscan** or the Display settings tab |

With `"composite"` (or its `"rgb"` alias) the NTSC filter runs a fast
Blargg-style wgsl post-pass between the PPU framebuffer and the letterbox
blit: a 5-tap horizontal blur, 15% scanline darkening on alternating
lines, and a subtle chroma fringe along strong luma edges. `"composite-rt"`
runs a heavier real-time NTSC encode/decode pass for a more faithful
composite signal. See [Display and audio](./display-and-audio.md) for a
side-by-side description.

A richer set of post-process filters (NES_NTSC, CRT / scanline, LMP88959,
hqNx / xBRZ, Bisqwit), the composable shader stack, and CRT presets live
under separate `[graphics.shader_stack]` and `[graphics.shader_presets]`
tables. These are managed from the in-app shader UI rather than hand-edited.

### `[audio]`

```toml
[audio]
sample_rate = 44100  # default
latency_ms = 60      # default
drc = true           # default
volume = 1.0         # default
muted = false        # default
channel_mask = 63    # default — bitmask, all six channels on (0x3F)
```

| Field | Type | Default | Notes |
|-------|------|---------|-------|
| `sample_rate` | u32 | `44100` | Preferred sample rate in Hz. The negotiated rate may differ if the audio device refuses 44.1 kHz; the audio engine is rebuilt at whatever rate the device opens at, so audio still sounds correct |
| `latency_ms` | u32 | `60` | Target audio-buffer latency in milliseconds. The dynamic-rate-control loop holds the output queue centred on this depth — lower it for tighter latency, raise it if you hear underruns on a loaded system |
| `drc` | bool | `true` | Dynamic rate control: a 4-tap Hermite resampler micro-bends the playback ratio to keep the queue centred on `latency_ms` without drift. Set `false` for a bit-exact passthrough (the APU's native output, no resampling) |
| `volume` | float | `1.0` | Master output volume, `0.0`–`1.0`. Adjust live with the Volume slider in **View → Settings… → Audio** |
| `muted` | bool | `false` | Mute all audio output. Toggle live with the Mute checkbox in the Audio settings tab |
| `channel_mask` | integer (bitmask) | `63` (`0x3F`, all on) | Per-APU-channel enable bitmask: bit 0 Pulse 1, 1 Pulse 2, 2 Triangle, 3 Noise, 4 DMC, 5 Mapper Audio (a set bit = audible). A studio/debug overlay applied at playback — it does not affect emulation accuracy. Easiest set via the six checkboxes in the Audio settings tab |

The APU emits via band-limited synthesis (blip_buf-style); a frontend
resampler stage then runs dynamic rate control against the live queue
occupancy. With `drc = false` that stage is a bit-exact passthrough.

### `[ui]`

The desktop UX shell settings, surfaced under **View → Settings… → Video**
(and the View menu). All apply live.

```toml
[ui]
theme = "dark"
pixel_aspect_correction = false
show_fps = true
show_lag_frames = false
pause_on_focus_loss = false
zoom_factor = 1.0
locale = "english"
```

| Field | Type | Default | Notes |
|-------|------|---------|-------|
| `theme` | string | `"dark"` | `"light"`, `"dark"`, `"system"` (follow the OS theme, falling back to dark), `"high-contrast"` or `"colorblind"` (a colorblind-safe dark theme) |
| `pixel_aspect_correction` | bool | `false` | Apply 8:7 NES-native pixel-aspect correction. Off by default so the shipped image stays pixel-exact |
| `show_fps` | bool | `true` | Show the FPS readout in the status bar |
| `show_lag_frames` | bool | `false` | Show the lag-frame counter (frames in which the game did not read its controllers) beside the FPS readout |
| `pause_on_focus_loss` | bool | `false` | Auto-pause emulation when the window loses focus, auto-resume on regaining it. Never overrides a manual pause and never auto-pauses during a netplay session |
| `zoom_factor` | float | `1.0` | Scale of the menus, panels and text, `0.5`–`3.0`. The NES image is not affected |
| `locale` | string | `"english"` | Language of the interface: `"english"` or `"spanish"` |

### `[recent_roms]`

The File → Open Recent MRU list. Managed by the emulator; rarely hand-edited.

```toml
[recent_roms]
paths = []
max_entries = 10
```

| Field | Type | Default | Notes |
|-------|------|---------|-------|
| `paths` | array of strings | `[]` | Most-recently-opened ROM paths, newest first. Missing files are greyed out in the menu |
| `max_entries` | usize | `10` | How many entries the list retains |

### `welcome_shown`

A top-level boolean (default `false`). Set to `true` and saved the first
time the Welcome modal is shown, so it never re-appears. Set it back to
`false` to see the first-run modal again.

### Feature sections (native-only)

A few additional sections appear only on native builds and only when you
use the corresponding feature; each is `#[serde(default)]`, so they are
absent until first written:

| Section / key | Purpose |
|---------------|---------|
| `[fds] bios_path` | Path to your user-supplied `disksys.rom` Famicom Disk System BIOS. Set once via the in-app prompt the first time you open a `.fds` image. RustyNES never ships a BIOS |
| `[netplay]` | Defaults for the netplay lobby — listen port, signaling URL, STUN servers, and `hosted_base_url` (the hosted services: browser lobby, TURN, and since v3.7.0 the spectate relay). v3.7.0 adds `desync_forensics` (opt in to the desync report; off by default, because it sends parts of this machine's state to the peer), `edge_match` (the relay match id to watch or publish under; viewers need no key, so anyone with the id can watch: leave it empty when hosting and each match gets a new random, unguessable one, shown in the netplay panel and not saved, so a viewer of one match cannot follow you to the next), `edge_publish` (publish the matches you host to the relay; off by default) and `edge_publish_key` (minted on the first publish and kept, so you can re-host your own match id; keep it private). See [Compatibility](./compatibility.md) for the netplay overview |
| `[retroachievements]` | Login state for the opt-in, native-only RetroAchievements integration (built only with the `retroachievements` feature). The issued token is persisted here after you log in once. `hardcore` (default `true`) says that you want hardcore mode; it is on only while you are logged in, or being logged in with that token |
| `[race]` | Ghost racing (v3.8.0): `online` (default `false`: use the hosted challenge service for the daily challenge, shared races and results. While it is off nothing new is sent; turning it off also ends what is under way, such as a run that is still being checked, but a request already sent is not called back. It also needs `[netplay] hosted_base_url`) and `display_name` (default `""`, shown beside results you send; nothing is filled in from the system); since v3.8.2 `clock` (default `true`), `ghost_strength` (percent, default `50`) and `ghost_tint` (default `"none"`), all three in the Ghost Race window too. Local racing and same-seed challenges need neither. See [Ghost racing](../ghost-racing.md) |
| `[emulation]` | Accuracy options, set from Settings > Emulation; the full list is in [`docs/frontend.md`](../frontend.md). Most are off by default; three are not: `fast_dotloop` is on, `ppu_open_bus_decay_cycles` is 38,400 NTSC CPU cycles, and `mmc3_irq_revision` is `auto`. v3.8.0 adds `dmc_unexpected_reload` (the **Late 2A03: repeated sample fetch** switch: the RP2A03H and 1990-on RP2A03G, NTSC only) and `mmc5a` (the **MMC5A (mapper 5)** switch), both `false` by default. Each hardware option is recorded in a movie and must match for netplay |

## Reload behavior

The config file is read **once** at startup, so hand-edits during a session
take effect on the next launch. Changes you make from inside the running
emulator are written back immediately and mostly applied without a restart:
a rebind, the `[ui]` toggles (theme, 8:7, FPS), the run-ahead picker, the
Settings window and the recent-ROMs list all persist as you change them. The
Input panel's **Export config…** writes a copy to a file you choose.
Before each save the previous file is kept as `config.toml.bak` (see
[File locations](./file-locations.md#config-directory)).

A saved palette, shader preset or latency measurement with a mistake in it, or
without a value it needs, is not used, and its values stay in the file; the
status bar says how many there are, and the log names each one. Any other setting whose
value is of the wrong kind (text where a number belongs) starts from its default, and the
rest are used as they are; the log names it, and the file is kept as described next, since
the next change you make saves it without that value. A file that
cannot be read at all is kept as `config.toml.corrupt.bak` (`.corrupt.2.bak` to
`.corrupt.9.bak` for later ones), and the settings start from their defaults. If
no copy can be made, the file is left alone and settings are not saved.

## Backing up your config

The file is plain TOML and safe to copy to another machine. Save data
(slot files in `<data_dir>/saves/<rom_sha256>/slot*.rns`) is a separate
directory; the config has no references to save files, so you can move
each independently. Game Genie cheats are likewise per-ROM, in
`<data_dir>/cheats/<rom_sha256>.toml`.

See [File locations](./file-locations.md) for everywhere the emulator
writes.

## See also

- [Controls](./controls.md) — full key-name table + the in-app rebind flow
- [Menu reference](./menus.md) — the menus and Settings window behind these keys
- [File locations](./file-locations.md) — paths per OS
- [Save states and rewind](./save-states-and-rewind.md) — how `[rewind]` is consumed
