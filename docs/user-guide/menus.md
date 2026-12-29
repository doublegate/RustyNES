# Menu reference

The desktop frontend frames the NES image with an always-on **menu bar**
across the top and a **status bar** along the bottom, both always present (unless
you hide the menu bar with `M` or View → Show Menu Bar). Debugger and tool panels
open directly as windows from the Tools and Debug menus — there is no overlay to
switch on first. The `` ` `` key toggles the status-bar RetroAchievements
read-out, not the debugger.

Every menu entry shows its keyboard accelerator on the right where one exists;
the hotkey and the menu item do exactly the same thing.

## Menu bar

The menus and their submenus at a glance (every entry is described in the sections below):

<!-- Diagram source: ../images/user-guide/menu-bar.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="../images/user-guide/menu-bar-dark.svg"><img src="../images/user-guide/menu-bar-light.svg" alt="The menu bar. File: Open Recent; Save States (Active Slot, Save to Slot, Load from Slot). Emulation: Run-Ahead; Speed; Famicom Disk System and Multicart, for games that use them; Data Recorder. View: Settings...; Theme; Window Size. Tools: Movies &amp; Recording (Replay / TAS, TAStudio); Ghost Race; Audio, Input; Game Data (ROM Info, ROM Database); Analysis (Latency Oracle, RAM Atlas, Pixel and Audio Provenance, Divergence Lens, BasicBot); HD Pack. Debug: Chip State; Memory; Execution; Symbols. Help: Documentation...; Keyboard Shortcuts; About"></picture>

Famicom Disk System and Multicart appear only for games that use them; Ghost Race is in the desktop version only. Source: the menu bar in `crates/rustynes-frontend/src/ui_shell.rs`.

### File

| Item | Key | Notes |
|------|-----|-------|
| Open ROM… | `F12` | Native file picker for a `.nes` / `.fds` ROM, or a `.rnbundle` Multi-Disk bundle |
| New Multi-Disk Bundle… | | Pick several `.fds` disks (or several cartridges) in order, then where to save the bundle; it is written and opened. See [Multi-Disk bundles](#multi-disk-bundles) (native only) |
| Open Recent ▸ | | The recently-opened ROMs; missing files are greyed out. "Clear Recent" empties the list |
| Close ROM | | Unload the game and go back to the empty window; asks first if its save could not be written or a TAStudio project is not saved; locked during netplay, like Open ROM |
| Save States ▸ Save State | `F1` | Save to the active slot |
| Save States ▸ Load State | `F4` | Load from the active slot |
| Save States ▸ Active Slot ▸ | | Pick the active slot (Slot 1 to Slot 8) used by `F1` / `F4` |
| Save States ▸ Save to Slot ▸ | | Save directly to a chosen slot (Slot 1 to Slot 8) |
| Save States ▸ Load from Slot ▸ | | Load directly from a chosen slot (Slot 1 to Slot 8) |
| Save States ▸ Manage States… | | Open the Save-States manager: a grid of slots, each with a thumbnail of the saved frame and its timestamp (or "Empty"), with per-slot Save / Load; the active slot is highlighted |
| Take Screenshot | | Write a PNG of the current frame (native only) |
| Copy Screenshot to Clipboard | | Copy the current frame to the system clipboard (native only) |
| Quit | `Esc` | Close the window cleanly; asks first if a recording, a TAStudio project or the game's save is not on the disk |

### Emulation

| Item | Key | Notes |
|------|-----|-------|
| Pause / Resume | `Space` | Toggle emulation; disabled while a netplay session is active |
| Reset | `F2` | Warm reset |
| Power Cycle | `F3` | Cold boot |
| Frame Advance | `\` | Step exactly one frame — meant for use while paused |
| Fast Forward (hold Tab) | `Tab` | Hint only — hold `Tab` to run unthrottled (audio muted); there is no toggle |
| Speed ▸ | `=` / `-` / `0` | Pick an emulation-speed preset — 25% / 50% / 75% / 100% / 150% / 200% / 300% (the current one is checkmarked). `=` steps up, `-` steps down, `0` resets to 100%. The speed is transient (always launches at 100%); the status bar shows it when it is not 100%. Audio pitch-shifts naturally at non-100% speeds — distinct from the muted hold-`Tab` fast-forward |
| Run-Ahead ▸ | | Choose the run-ahead depth, 0–3 frames. **Tools → Analysis → Latency Oracle** can measure the depth this game actually needs. Not in the browser version, which has no run-ahead |
| Region | | Read-only NTSC / PAL / Dendy label |
| Vs. Insert Coin | `F10` | Vs. System games only — insert a coin into acceptor #1 |
| Famicom Disk System ▸ | `F9` | FDS games only — Swap Disk Side, plus direct side selection and Eject. `F9` works without opening the menu. A disk set opened from a bundle lists its sides by name ("Disk 1 side A", ...) |
| Multicart ▸ | | Only while a cartridge bundle is open — its slots by name; pick one to load it |
| Scan Barcode… | | Datach games (mapper 157) only — open the barcode reader. Locked during movie playback and netplay |
| Data Recorder ▸ | | The Famicom Data Recorder: Attached, Play / Record / Stop, Rewind, and (native only) Load Tape (WAV)… / Save Tape (WAV)… |

Swap Disk Side lives in the Famicom Disk System submenu; `F9` does the same
without opening a menu.

#### Multi-Disk bundles

A bundle (`.rnbundle`, v3.5.0) is a short text file naming a set of images,
opened like a ROM (File → Open ROM, Open Recent, drag-and-drop, the command
line):

```toml
name = "Zelda no Densetsu"

[[slot]]
name = "Disk 1"
path = "zelda-disk1.fds"

[[slot]]
name = "Save disk"
path = "zelda-save.fds"
```

- **All `.fds`:** a game dumped as one file per disk plays as ONE disk set;
  the Famicom Disk System menu lists every side by name, and the disk save
  is kept for the set.
- **All cartridges (`.nes` / `.unf` / `.unif`):** the first slot loads and
  Emulation → Multicart switches between them; each is its own game with its
  own saves.

Paths are relative to the bundle file (or absolute); a slot without a `name`
uses its file name. File → New Multi-Disk Bundle… writes one for you; rename
the slots by editing the file. Mixing disks and cartridges in one bundle is
refused with a message.

A same-name soft patch (`.bps`, `.ups` or `.ips`) is found beside the
cartridge it patches: `game.ips` next to `game.nes` applies whenever that slot
loads, and a patch named after the bundle file is not used. A disk set is not
patched this way; list a patched disk image in the bundle instead.

### Tools

These open as floating windows directly — you do **not** need the debugger
overlay for them. On native, every one can be popped out into its own OS window;
the web build always renders them docked.

Grouped by task since **v2.3.6**; the menu had grown to twenty flat entries.

| Item | Key | Notes |
|------|-----|-------|
| Cheats… | | Game Genie and raw RAM cheats. Kept at the top level as the most-used panel. During a movie, netplay or `TAStudio`, a change to a Game Genie code takes effect when it ends. RAM cheats are off during a movie or netplay; in `TAStudio` they stay on while the game runs, and a change to them takes effect at once, but they are not applied while it seeks to a frame |
| Movies & Recording ▸ | `F6` / `F7` / `F8` | Record / Play / Branch a TAS movie; import & export `.fm2` / `.bk2` and `.srt` subtitles; TAStudio; Replay / TAS; Record A/V…; Export Last 30s (`.rnm`) |
| Ghost Race ▸ | | Record a Run, Race Personal Best, Race a Movie File… (a `.rnm` from v3.7.4 or later), Restart Race (`[`), Turn Ghost Off (`]`), End Run, Find my character, Mark my character, That's not me, and Ghost Race Window (v3.8.0, native only, needs a loaded game) — see [Ghost Race window](#ghost-race-window) and [Ghost racing](../ghost-racing.md) |
| Audio ▸ | | NSF Player (NSF / NSFe playback), Audio Mixer (per-channel balance, scopes, VU) |
| Input ▸ | | Input Display (pads + every expansion peripheral), Virtual Pad (on-screen controller, native only) |
| Game Data ▸ | | ROM Info (read-only browser), ROM Database (per-game override editor) |
| Analysis ▸ | | Latency Oracle, Pixel Provenance, Audio Provenance (what wrote each APU register, and the per-CPU-cycle mix trace), RAM Atlas, Divergence Lens, BasicBot — see [Analysis tools](./analysis-tools.md) |
| HD Pack ▸ | | Load / unload an HD pack, Pixel Inspector, Build HD Pack (native, opt-in feature) |
| Netplay… | | Host or join a rollback session (native only). Since v3.7.0 the panel can also publish a match to the hosted relay, so spectators can watch from any point by match ID. It also has an opt-in desync report, which both peers must enable, naming the frame and byte where the two consoles first differed ([`netplay-session.md`](../netplay-session.md)) |
| RetroAchievements… | | Login, achievements, leaderboards, and hardcore mode, which takes a login to be on ([what it blocks](./troubleshooting.md)) (native only, opt-in feature) |

Netplay and RetroAchievements sit below a separator at the top level rather than
in a submenu: they change what the *session* is, rather than being a tool you
point at the game.

#### Ghost Race window

**Tools → Ghost Race ▸ Ghost Race Window** (v3.8.0, desktop only) holds
everything the menu does, plus:

- **Race last run**, **Save last run…** and **Keep last run**; **Kept runs**
  lists the runs kept for this game, each with a **Race** button.
- **Load map…** for a ghost map. A game without one shows no ghost (v3.8.2;
  until then every sprite of the ghost's screen was drawn); the race, its clock
  and its result work as ever. **Show its whole screen** draws all of it, which
  suits only a game that does not scroll.
- **Find my character** (v3.8.2), for a game with no map: RustyNES searches a
  recording, outlines a character and asks whether it is you. **That's not me**,
  here and in the menu, takes the answer back.
- **Mark my character** (v3.8.2), when that finds nobody or somebody else: click your
  character in a few frames of a recording
  ([how it works](../ghost-racing.md#mark-my-character)).
- **Same-seed challenge**: a **Seed** and a **Goal**, then **Start from seed**
  or **Start from here**; **Open challenge…** and **Save challenge…** read and
  write a `.rnchallenge` file you can give to someone else, so both of you start
  from the same machine state. A challenge started from a seed opens in later
  versions; one started from here (a save state) may not. **Downloaded challenges** lists the ones kept from the
  service, each with **Run**.
- **Online challenges**, off until you tick **Use the online challenge
  service** (it also needs `[netplay] hosted_base_url`; see
  [Configuration](./configuration.md)): **Display name**, **Today's
  challenge**, **Create a race**, **Join**, **Show results** and **Send my last
  run**. The service cannot check a run, so a listed time is a claim until
  **Check** has replayed it on your own copy of the game.

A movie, TAStudio, a race and netplay all run the game on save memory that is
not yours; see [Status bar](#status-bar) for the notice that says so.

### View

| Item | Key | Notes |
|------|-----|-------|
| Settings… | | Open the tabbed Settings window (Video / Shaders / Audio / Input / Emulation) |
| Theme ▸ | | Light / Dark / System / High Contrast / Colorblind-Safe |
| 8:7 Pixel Aspect | | Toggle NES-native pixel-aspect correction (default off) |
| Hide Overscan | | Crop the top and bottom 8 NES scanlines (the CRT-hidden overscan area); default off (`[graphics] hide_overscan`) |
| Fullscreen | `F11` | Toggle borderless fullscreen (native only) |
| Window Size ▸ | | Resize the window to an integer multiple of the NES resolution — 1x (100%) / 2x (200%) / 3x (300%) / 4x (400%) (native only) |
| Show FPS | | Toggle the FPS readout in the status bar |
| Show Lag Frames | | Toggle the lag-frame counter (frames in which the game did not read its controllers) beside the FPS readout (default off) |
| Pause When Unfocused | | Auto-pause emulation when the window loses focus, auto-resume when it regains focus (default off; never overrides a manual pause or a netplay session) |
| Show Menu Bar | `M` | Hide / show the menu bar itself |

### Debug

Grouped by what is being inspected since **v2.3.6**. Every entry opens its own
window; there is no overlay to toggle first.

| Item | Notes |
|------|-------|
| Performance Monitor | Frame-timing, audio-queue and pacing telemetry |
| Chip State ▸ | CPU, PPU, APU, OAM, Mapper — per-chip register and internal state |
| Memory ▸ | Memory (live hex view), Memory Compare (RAM Search + RAM Watch) |
| Execution ▸ | Trace Logger, Watch / Breakpoints, Event Viewer, Lua Script |
| Cartridge Info / Header Editor… | Inspect and edit a ROM header on disk (native only) |
| Symbols ▸ | Load Symbols (`.sym` / `.mlb` / `.nl`), Clear Symbols (native only) |

> The old **Show Debugger** entry was removed in v1.7.1 when the debugger toolbar
> was retired — every panel now opens directly. The `` ` `` key toggles the
> status-bar RetroAchievements read-out, not the debugger.

### Help

| Item | Notes |
|------|-------|
| Documentation… | The in-app manual (native only) |
| Keyboard Shortcuts | The keys as they are bound now, for the emulator, the pads, the Power Pad, the Family BASIC keyboard and the microphone |
| About | Version, license, and project link |

## Status bar

The bottom bar shows the current state at a glance:

- the loaded **ROM name** (or "No ROM loaded"),
- **Saving is off: load the game again** (amber, v3.8.0) — see below,
- the detected **region** (NTSC / PAL / Dendy),
- the **mapper** name,
- the active **run-ahead** depth (when non-zero),
- the active **emulation speed**, shown only when it is not 100%,
- the run state — **Running**, **Paused** (yellow), or **Netplay** (blue),
  followed during netplay by the ping / frame / rollback read-out,
- **REC movie** or **PLAY movie**, **REC A/V** and **HD-Pack REC** while one
  of those runs,
- the RetroAchievements read-out, when logged in (`` ` `` switches its short
  and long form),
- the **FPS** readout, right-aligned (hidden when View → Show FPS is off), and
  the **Lag** counter beside it when View → Show Lag Frames is on.

**"Saving is off: load the game again"** (v3.8.0). A movie, TAStudio, a ghost
race and netplay run a game that saves to a battery on save memory that is not
yours: the movie's, or an empty one. Nothing the game saves is kept, even after
a movie has played to its end, until you load the game again (File → Open
Recent, or open the file again) or, from v3.8.2, use Emulation → Power Cycle:
both start the game from nothing with your own save. The notice stays on the bar for as long as that
is true. It is not shown during a netplay session itself, because loading the
game again would end the session; it appears once the session is over. Before
a movie, TAStudio or netplay starts, the game's own save is written to disk; if it cannot be
written (a full disk, a read-only folder), the session is refused with the
reason and the save is kept.

When emulation is paused the NES viewport dims (~40% black) with a large
centered **PAUSED** label; the menu bar and status bar stay at normal
brightness.

## Settings window

**View → Settings…** opens a tabbed dialog:

- **Video** — theme, language (English / Spanish), 8:7 pixel-aspect, the FPS
  and lag-frame readouts, UI scale, then present mode, the NTSC filter, the
  Hide Overscan toggle, overscan and palette.
- **Shaders** — the post-process shader stack and its presets.
- **Audio** — sample rate, audio latency (`latency_ms`), the
  dynamic-rate-control toggle, a master **Volume** slider (0–100%) and a
  **Mute** checkbox, and six per-channel mute checkboxes (Pulse 1, Pulse 2,
  Triangle, Noise, DMC, Mapper Audio), all on by default.
  In the browser version only the volume, mute, filter and channel settings are there;
  the browser decides the rest.
- **Input** — the full rebind panel (the same one Tools → Input surfaces),
  plus an analog-stick **deadzone** slider (0.05–0.95) for the gamepads,
  applied live.
- **Emulation** — run-ahead depth, rewind sizing, and the **Accuracy**
  options: hardware choices such as the Famicom console, the MMC3 IRQ revision
  and the PPU open-bus decay. v3.8.0 adds two switches here, both off by
  default:
  - **Late 2A03: repeated sample fetch** — the RP2A03H and RP2A03G chips made
    from 1990 on sometimes fetch and play a one-byte DPCM sample twice. NTSC
    only.
  - **MMC5A (mapper 5)** — run mapper 5 games on the later MMC5A chip, with its
    hardware timer. No released game needs it; it is for homebrew.

  Like the other hardware options, each is recorded in a movie, and both
  netplay peers must have the same setting. A change is held back while netplay
  or a movie runs.

  At the end of the tab is the **FDS BIOS**: the `disksys.rom` that Famicom Disk
  System games start from (desktop only; the web version asks for the file itself).
  The video recorder's options (codec, quality, audio bitrate, sync offset) are at
  the end of the **Video** tab, in a build that has the recorder (`av-record`, part
  of the `full` build). Until v3.8.2 neither could be reached from the menus.

The Video / Audio / Emulation tabs each end with a button (two-click confirm) that
restores one section's settings to their defaults and re-applies them live. It names the
section: **Reset graphics to Defaults**, **Reset audio to Defaults**, **Reset
latency/rewind to Defaults**. The recorder's options and the FDS BIOS are not among them.

Changes to the theme, pixel-aspect, FPS, volume/mute, per-channel mutes,
overscan, and deadzone apply live; the rest note where a restart is needed.

## First-run Welcome

On a brand-new install (no config file yet) a one-time **Welcome** modal appears
with a quick-start shortcut list. Dismiss it with **Get Started**, the close
button, or by clicking away — it never re-appears once shown.

## See also

- [Controls](./controls.md) — the full key list and how to rebind
- [Configuration](./configuration.md) — the `[ui]` config section behind these toggles
- [Debugger](./debugger.md) — the Debug-menu panels
- [Ghost racing](../ghost-racing.md) — racing a recorded run, and challenges
