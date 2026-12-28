# Troubleshooting

Pragmatic answers to common problems. The debugger and tool panels — opened
directly from the Debug and Tools menus — are your friend here, and the status
bar's `FPS:` readout (View → Show FPS) alone diagnoses about half of the
issues on this page.

## "The ROM won't load — mapper N is not yet implemented"

The status bar says "Failed to load ROM: mapper N is not yet implemented":
the cartridge uses an iNES mapper number RustyNES doesn't implement.
See [Compatibility](./compatibility.md) for the supported mappers (265
families covering well over 95% of the licensed library).

If your ROM is a homebrew title that uses a less common mapper, please
file an issue with the mapper number, the ROM's SHA-256, and (if
applicable) a public link to the homebrew project. Adding a mapper is
tractable work; we triage by popularity / cultural impact.

## "ROM file not found"

The path on the command line doesn't resolve to an existing file. Things
to check:

- Did you `cd` to a different directory before launching?
- Does the file actually have a `.nes` extension (not `.nes.txt` from a
  bad download)?
- On Windows, is the path quoted if it contains spaces? (`rustynes
  "C:\My ROMs\game.nes"`)

The command is case-sensitive on Linux and macOS, case-insensitive on
Windows.

## "Black screen on launch"

The window opens but stays black. Likely causes:

1. **The ROM is corrupt or truncated.** Re-dump it. A 24,592-byte file
   is iNES header (16) + 16 KiB PRG, which is too small for almost any
   real game — a successful dump is typically tens to hundreds of KiB.
2. **The game expects a specific region.** A PAL game running at NTSC
   timing may run too fast and trip an early-init check that aborts to
   a black screen. Re-header the ROM with the correct NES 2.0 region
   byte.
3. **Your GPU driver can't open a wgpu surface.** Check stderr for a
   wgpu error message. Updating GPU drivers usually fixes it.

If a debugger panel opens (Debug -> Chip State -> CPU) but only the panel
draws — no game graphics under it — the renderer is alive but the emulator
isn't producing frames. Check the CPU panel: if PC isn't advancing, the
CPU is jammed. The flag row will show `JAMMED` in red.

## "No audio"

Symptom: the game runs visually but no sound plays. Stderr usually has
a `rustynes: audio disabled: <reason>` line at startup.

Common causes by OS:

| OS | Likely reason | Fix |
|----|---------------|-----|
| Linux | ALSA can't find a default output, or the PulseAudio / PipeWire compatibility layer isn't installed | `pactl list short sinks` to confirm a default sink exists; install `pipewire-alsa` or `pulseaudio-alsa` |
| macOS | Output device permissions or a different default device | System Settings -> Sound -> Output |
| Windows | Exclusive-mode lock on the device | Close other audio apps; in Sound settings disable "Allow apps to take exclusive control" for the default device |

If audio init succeeded but you still hear nothing, the device may be
muted at the OS level, or your default output may be a virtual sink
that's not connected to anything. Also check the in-app controls in
**View → Settings… → Audio**: the master **Volume** slider, the **Mute**
checkbox, and the six per-channel mute checkboxes (a muted channel is
silenced even when everything else is fine).

## "Audio crackles or stutters"

The audio ring underruns (or hard-resyncs) when the emulator can't keep
the buffer fed — this is audible as crackles or a brief gap.

Common causes:

- **The emulator is briefly slow** — usually because the host system is
  under load. Check the status bar's `FPS:` readout (View -> Show FPS): drops below
  the target (60.1 NTSC / 50.0 PAL) cause crackles.
- **Audio latency set too low for the system.** Raise `[audio] latency_ms`
  (default 60) to give the dynamic-rate-control loop more headroom on a
  loaded machine.
- **The device's sample rate doesn't match the configured rate.** Try
  setting `[audio] sample_rate` to match your device's native rate
  (often 48000 on Linux/PipeWire, 44100 or 48000 on Windows).
- **Heavy use of the rewind / save-state load** — these stall the
  emulator briefly. Expected behavior.

Persistent crackles on a fast machine with the right sample rate are a
bug — please file an issue with your OS, audio backend, and the
device's reported sample rate.

## "The game runs too fast / too slow"

Tick **View → Show FPS** and check the `FPS:` readout in the status bar.

| You see | Likely cause | Fix |
|---------|--------------|-----|
| ~60 fps for an NTSC game | Correct | (Nothing) |
| ~50 fps for a PAL game | Correct | (Nothing) |
| ~60 fps for a PAL game (visually too fast) | iNES 1.0 header has no region byte; defaults to NTSC | Re-header the ROM as NES 2.0 with byte 12 bits 0-1 = 01 (PAL) |
| ~120-300 fps regardless of region | Wall-clock pacing isn't running (would only happen on a bug — please report) | (File an issue) |
| Below the target on a modern machine | System load, GPU driver issue, or audio device hijacking the main thread | Check other process load; try `[graphics] ntsc_filter = "off"`; try `[audio] sample_rate` matching your device |

Emulation is paced by wall-clock time, so any monitor refresh rate works
(a high-refresh monitor will not run the game fast). If you do see a
multiple-of-refresh speed-up, that would be a bug — please report it.

## "Save state load did nothing / corrupted state"

`F4` loads the active slot (default slot 0) for the current ROM. Failures
show on the status bar ("Load state failed: ..." or "State refused: ...")
and log to stderr; the running emulator state is unchanged. (That has held
since v2.7.4. Before it, a slot rejected at its CPU section left the game
half-restored; reset or reload the ROM if an older build did that.)

| stderr says | Meaning | Fix |
|-------------|---------|-----|
| `load state failed: save-state I/O at <path>: No such file` | You haven't saved into this slot yet for this ROM (or the SHA-256 changed) | Save first (`F1`), then load |
| `... saved by an older release of RustyNES ...` or `... is from an older release ...` | The state was written by an earlier release whose states this one cannot read; v3.0.0 refuses every state from v2.9.9 and earlier, and v3.8.0 a few kinds from v3.7.6 ([the list](./save-states-and-rewind.md)) | Re-create the state from the game (an in-game save survives in the battery `.sav`) |
| `restore failed: ...` (any other variant) | The slot file is corrupt or from an incompatible version | Delete the slot file from `<data_dir>/saves/<rom_sha256>/slot{N}.rns` and re-save |

Each ROM has its own save directory keyed by SHA-256 — if you re-dumped
the ROM (or downloaded a different copy), the new SHA-256 means a fresh
save directory. The old slot files remain untouched in the original
directory. Since v2.9.8 the SHA-256 covers the ROM without its 16-byte
header, so correcting a header no longer loses saves, but saves made by
v2.9.7 or earlier are under the old key and are not found.

## "Netplay refuses to connect"

Since v3.0.0 a refused session says why, on a v3.0.0 (or later) client:

| Message | Meaning | Fix |
|---------|---------|-----|
| "a different ROM" | The peers loaded different games | Load the same dump on both sides |
| "...different emulation settings..." | An emulation option differs (console model, chip revisions, power-on state, overclock...) | Match the settings on both sides |
| "the peer runs an older version of RustyNES (v2.9.9 or earlier)..." | The other player runs a version from before the emulation epoch | Both players update to the same release |
| "...a version of RustyNES that emulates differently (emulation epoch ...)" | The two releases emulate differently | Both players use releases with the same epoch |

A v2.9.9 or older client cannot read a v3.0.0 handshake, so on its side the
connection simply times out. In a two-player session between releases of
different epochs both players see the reason if the host runs v3.8.2 or later. An
older host shows it on its own side only, and the joining player sees the
connection time out.

See [Save states and rewind](./save-states-and-rewind.md) for the file
layout and [File locations](./file-locations.md) for `<data_dir>` per
OS.

## "Load state disabled (hardcore)"

You are logged in to RetroAchievements, or being logged in with the login saved
here, and hardcore mode is on. RetroAchievements forbids loading states, rewind,
cheats, slow motion, frame advance, the debugger, scripts and ghost races in that
mode. To use them, open **Tools → RetroAchievements…** and untick **Hardcore
mode**, or log out. The game goes on.

- **Hardcore needs a login** (v3.8.2). Without one the ticked box changes nothing.
  Up to v3.8.1 it blocked all of the above even for a player with no account;
  unticking it was the way round.
- **Hardcore restarts the game** when it starts over a running one: when you log
  in or tick the box. Battery and disk saves are kept. If you are recording or
  playing a movie, in a race or a netplay session, in TAStudio, or have unsaved ROM edits,
  logging in restarts nothing, and hardcore starts at the next **Power Cycle** or
  game. (TAStudio and ROM edits outlast a Power Cycle: the notice says what to do
  first.) Until then your unlocks are casual ones.
- **If the saved login fails**, or the server does not answer for about 30 seconds,
  hardcore goes off and a notice says so. Losing the connection later does not log
  you out: hardcore stays on and unlocks are sent when the server is back.

## "Rewind doesn't go back"

Symptom: hold `F5`, nothing happens.

- **Check `config.toml`.** If you have `[rewind] enabled = false`, the
  ring isn't capturing and `F5` is a no-op.
- **You may be at the start of the ring.** The ring fills as the
  emulator runs; if you press `F5` immediately on launch, there's
  nothing to rewind to. Play for a few seconds first.
- **The rewind key may be remapped.** Check `[input.system] rewind` in
  `config.toml`, or the **Input** tab of **View → Settings…**.

## "Wrong colors / weird visual artifacts"

| Symptom | Likely cause |
|---------|--------------|
| Whole image is too dark / too bright | The NTSC filter is on (`[graphics] ntsc_filter`) — set to `"off"` for pure-pixel output |
| Faint orange/teal fringe along pixel edges | Same — that's the simplified chroma fringe (deliberate when filter is on) |
| Visible scanlines | Same — 15% darkening on alternating lines (deliberate when filter is on) |
| Wrong palette colors | The NES has 64 colors; ours match Mesen's defaults. If a specific game looks "off" compared to real hardware, this is interesting — please file an issue with a screenshot |
| Sprite flicker that real hardware doesn't have | Likely a real PPU accuracy edge case. The sprite-evaluation pipeline passes the blargg suite but residual scanline-precision gaps exist — see [Compatibility](./compatibility.md) |

## "The window is too small / too big"

You can resize the window freely — drag the edges or maximize. The
emulator preserves the NES aspect ratio with letterboxing or
pillarboxing as needed.

For preset sizes, use **View → Window Size** to scale the game to 1x–4x
the NES resolution (the chrome stays a fixed readable size and the game
letterboxes inside it). Press `F11` (or **View → Fullscreen**) for
borderless fullscreen and `Esc` to leave it.

## "I lost my settings"

Likely you (or an installer) wrote a malformed `config.toml`. On the
next launch the emulator falls back to defaults and the malformed file
is left untouched. Either fix the file by hand (it's plain TOML) or
delete it and let the emulator write a fresh one: settings save
themselves as soon as you change one in **View → Settings…**.

See [File locations](./file-locations.md) for the path.

## "I want to share my setup"

The config file is plain TOML, no machine-specific paths inside, so it's
safe to copy. Save data is keyed by ROM SHA-256, so as long as the
recipient has the same dump of the ROM, your save states load on their
machine.

## "Disk save could not be read; this session will not save"

A Famicom Disk System game's save is there (`fds-saves/` in the data folder), but
RustyNES may not read it: its permissions do not allow it, or the drive reported an
error. The game starts from the original disk, and RustyNES leaves your file alone
for as long as it runs (from v3.8.2; before, the game's next save replaced it).

Close the game first. Then it depends on the reason, which the message ends with:

- **Permission denied:** let your user read and write the file again, and load the
  game.
- **Anything else, such as an input/output error:** the drive is the problem, and
  changing permissions does not help. Copy what can still be copied to another drive,
  the `fds-saves/` folder first, and repair or replace the drive. Then put the file
  back and load the game.

## "The disk save is damaged; the game starts from the original disk"

A Famicom Disk System game's save was read, but it is not a disk any more (cut
short, or not a disk save at all). From v3.8.2, RustyNES keeps a copy beside it
before the game's next save replaces it: the same name with `.corrupt.bak` at the
end, or `.corrupt.2.bak` and on when an earlier copy is there. (The RetroArch core
says this in RetroArch's log, in slightly different words.) To put a repaired copy
back on the desktop or in RetroArch, close the game and give the copy the save's own
name. When no copy could be made, the message says so; your file is then left alone,
and that session is not saved.

## "The status bar says: Saving is off: load the game again"

After a movie, TAStudio, a ghost race or a netplay session, the battery save of
the game is not written until the game is loaded again (v3.8.0). Those sessions
start from their own copy of the cartridge's memory, and writing it back would
replace your save. Load the game again (File ▸ Open Recent) before playing on,
or use **Power Cycle** (`F3`), which brings your own save back from v3.8.2 on.
Reset does not: the game goes on from the movie's progress after it, and its next
save would put that over yours.
On the desktop, a movie, TAStudio or netplay session is refused, with the
reason, when the save could not be written first, for example on a full disk.
The browser works differently: starting a movie there sends the save to the
browser's storage and starts at once, without waiting for the write to finish,
and a write that fails is kept and tried again rather than refusing the movie
(an online session does wait until the save is stored). So in the browser your
latest save may not be stored yet at the moment the movie starts: give it a
moment before closing the tab.

These browser fixes (keeping the save through netplay and movies, and the
current version on the first visit) were tried in Chromium only, not yet in
Firefox or Safari.

## "The web page shows the previous version"

Until v3.8.0 the browser build showed its stored copy first and the new version
only on the next visit. It now asks for the current page each time. It still
uses the stored copy when you are offline, when the server answers with an error,
or when the answer takes more than three seconds (a late answer is then ready for
the next visit), and the first visit after v3.8.0 itself may still show the old
one: load the page again, or force a reload (Ctrl+Shift+R, or
Cmd+Shift+R on a Mac). Saves in the browser are no longer overwritten by netplay
or movies (v3.8.0); one overwritten earlier is gone unless a save state holds it.

## "The ghost does not show in a race"

Ghost racing (**Tools → Ghost Race**, desktop only) draws the ghost into the
picture you see. There are three usual reasons why it is not there:

- **The game has no ghost map** (v3.8.2). RustyNES then does not know which
  sprites are the player, and draws none. Press **Find my character** in the
  Ghost Race window, or **Mark my character** if that finds nobody, load a map, or tick **Show its whole screen**.
- **A filter or an HD pack.** The Bisqwit NTSC filter, shaders that read the
  console's colour numbers, and HD packs build the image from the console's own
  picture data, so the ghost does not appear under them: switch the filter off,
  take the shader out under **Settings → Shaders**, or unload the HD pack while racing. The window says so.
- **The computer is busy.** A ghost picture that is late is left out, and the
  ghost comes back when it has caught up.

FDS disks, NSF files and
Vs. DualSystem cabinets cannot be raced. See
[`docs/ghost-racing.md`](../ghost-racing.md).

## Filing a bug

When reporting a bug, please include:

- Your OS and CPU architecture.
- The ROM's SHA-256 (run `sha256sum your.nes` on Linux/macOS, or
  `certutil -hashfile your.nes SHA256` on Windows).
- The mapper number (the `Mapper` panel in the debugger shows it).
- A screenshot or short capture if visual.
- Stderr output from the run (run from a terminal, copy/paste anything
  prefixed with `rustynes:`).
- For save state issues: the contents of `<data_dir>/saves/<rom_sha256_hex>/`.

Issues go to <https://github.com/doublegate/RustyNES/issues>.

## See also

- [Compatibility](./compatibility.md) — what's known to work and what isn't
- [Debugger](./debugger.md) — the panels referenced throughout this page
- [File locations](./file-locations.md) — paths to inspect when something looks wrong
