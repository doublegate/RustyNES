# Debugger

The chip inspectors open from the **Debug** menu, each in its own window.
They draw on top of the running game; the emulator continues to run while
they are open. The inspection panels are read-only — opening, scrolling, or
interacting with them never advances emulator-visible state. (A few opt-in
*editing* tools — the hex editor's write mode, the inline 6502 assembler,
and the iNES / NES 2.0 header editor — do write into emulator state when you
ask them to; they are clearly separate from the read-only inspectors.)

The debugger is most useful if you're poking at a homebrew ROM, writing
your own NES game, or chasing a compatibility issue. End-users who only
want to play games can leave it closed.

This page tours the core inspection panels. RustyNES also ships a
Mesen2-class set of advanced debug tools — see
[Advanced debug tools](#advanced-debug-tools) at the end.

## The Debug menu

| Entry | Opens |
|-------|-------|
| Performance Monitor | Frame timing and pacing |
| Chip State ▸ | CPU, PPU, APU, OAM, Mapper |
| Memory ▸ | Memory (hex viewer and editor), Memory Compare |
| Execution ▸ | Trace Logger, Watch / Breakpoints, Event Viewer, Lua Script |
| Cartridge Info / Header Editor... | The iNES / NES 2.0 header editor (desktop only) |
| Symbols ▸ | Load Symbols (.sym/.mlb/.nl)..., Clear Symbols (desktop only) |

Each panel is an egui window — drag the title bar to move, drag the edges
to resize. None is open by default.

The fps readout lives in the bottom status bar (tick **Show FPS** in the
View menu). With pacing working correctly the
fps reads ~60.1 on NTSC ROMs and ~50.0 on PAL/Dendy. Big deviations are
diagnostic — see [Troubleshooting](./troubleshooting.md).

> **Before v1.7.0** the `` ` `` (Backquote) key toggled a debug overlay with
> a toolbar of panel checkboxes. That overlay is gone. The key now switches
> the status bar's RetroAchievements read-out between its short and long
> forms.

## Panels

### CPU panel

| Section | What's shown |
|---------|--------------|
| Register row | `A`, `X`, `Y`, `S`, `PC` in hex |
| Flag row | Status register bits `N V _ B D I Z C` color-coded green when set |
| Cycle counter | Cumulative CPU cycles since power-on |
| `JAMMED` indicator | Lights up if the CPU executed an undocumented JAM opcode |
| Goto field | Type a hex address (`$C000` or `C000`) and press Enter to anchor the disassembly there |
| Follow PC checkbox | When ticked, the disassembly retracks PC every frame |
| Disassembly | Scrollable list of 32 instructions starting at the anchor; the current PC line is highlighted yellow |

The disassembler covers all 151 documented 6502 opcodes. Undocumented
opcodes render as `.byte $XX` rather than guessing at the mnemonic.

### PPU panel

Five sub-tabs:

- **Registers** — current scanline / dot / frame; the four memory-mapped
  registers (`PPUCTRL`, `PPUMASK`, `PPUSTATUS`, `OAMADDR`); internal
  scroll state (loopy `v`, `t`, `fine_x`, `w_toggle`); current BG and
  sprite pattern table bases; 8x8 vs 8x16 sprite size; NMI line state.
- **Patterns** — both pattern tables ($0000 and $1000) rendered as 128x128
  egui textures. Background palette 0 is used for the colors.
- **Nametables** — pick one of NT0..NT3 with the radio buttons; the
  selected nametable is drawn at 384x360 with per-tile attribute palette.
  On an MMC5 game that uses its vertical split, a **Split** button shows
  the split region's own nametable (read only).
  When the current loopy-v points into the same nametable, yellow
  crosshairs mark the scroll cursor.
- **Palette** — the 32 palette RAM bytes shown as 4x4 grids of color
  swatches with the NES color index in hex on each cell.
- **Scanline trace** — tick **Record** to list the scroll- and
  rendering-affecting register writes (`$2000`, `$2001`, `$2005`, `$2006`)
  grouped by the scanline they landed on, which shows mid-frame scroll
  splits.

### OAM panel

Sprite inspection:

- **Header line** — sprite count (always 64) and current sprite size
  (8x8 or 8x16) read from `PPUCTRL`.
- **Scrollable sprite list** — one row per sprite: `#i  x=X y=Y
  tile=$TT  pal=P  pri=fg|bg  flip=-|h|v|hv`.
- **Sprite grid** — all 64 sprites rendered as a 128x128 image (an 8x8
  grid of 2x-upscaled 8x8 tiles). Uses the current sprite pattern base
  and sprite palettes 4..=7. Bear in mind this preview always shows the
  primary 8x8 tile — 8x16 sprites' second halves aren't drawn here.

### APU panel

Audio inspection:

- **Status line** — current output value of each of the five channels
  (`P1`, `P2`, `TRI`, `NSE`, `DMC` — pulses and triangle 0..15, DMC
  0..127) plus the `FRAME-IRQ` and `DMC-IRQ` flags.
- **Per-channel scopes** — 256-sample rolling oscilloscope traces for
  each of the five channels. The sample is taken once per overlay redraw,
  not at the audio output rate, so the scope is a visualization, not a
  bit-exact waveform capture.

The scope buffer only updates while the APU panel is visible — closing
the panel halts the per-frame tap.

### Memory panel

Hex viewer over the console's address spaces:

- **CPU bus / PPU bus / OAM / PRG-ROM / CHR-ROM tabs** — pick which space
  to view. The ROM tabs are by offset in the ROM image and have nothing to
  show for a board without that ROM (CHR-RAM, FDS, NSF).
- **goto field** — type a hex address (`$1234` or `1234`) and press
  Enter to jump to a 16-byte-aligned origin near it.
- **- / + buttons** — page backwards or forwards 256 bytes.
- **find field** — search for a byte sequence (`DE AD BE EF`); **Access
  heatmap** tints bytes read or written in the last frame.
- **16x16 byte grid** — 256 bytes per redraw; each row shows the row
  address, 16 bytes in hex, then an ASCII column on the right.

Memory reads through the panel use side-effect-free peek paths — they
don't clear the VBL flag, advance the PPUDATA buffer, or shift
controller bits. The one documented exception is MMC2's CHR-fetch
latch, which can update on a peek and is accepted as such.

### Mapper panel

Mapper-specific bank registers and IRQ state:

- **Header** — `Mapper #N - <name>` and current mirroring mode.
- **PRG banks** — current value of each PRG bank slot the mapper exposes.
- **CHR banks** — same for CHR.
- **IRQ counter** — the mapper's IRQ-related state (counter, reload
  value, enabled flag, pending flag), if it has one.
- **Extra** — anything else worth surfacing (PRG-RAM enable / protect,
  mode bits, ExRAM mode for MMC5, etc.).

The exact set of fields depends on the mapper. Empty sections are
suppressed, so an NROM cartridge shows almost nothing while an MMC5
cartridge fills the window.

### Input bindings

Rebinding is no longer a debugger panel: open **View → Settings…** and
select the **Input** tab. See [Controls](./controls.md#two-ways-to-rebind)
for the full flow.

## Notes on panel behavior

- **Closing a window stops its recording.** The Trace Logger, the Event Viewer,
  Pixel and Audio Provenance, the profiler, the Memory heatmap and access counters
  and the Watch lists record only while their window is open, because each of them
  costs time on every frame. Move or detach the window if you want it out of the
  way. What it has recorded is still there when you open it again, with three
  exceptions: Pixel and Audio Provenance forget theirs and need arming again, a
  profile ends, and the access counts start afresh. A recording that two windows use
  goes on until the second is closed: the Event Viewer's while the PPU window is open,
  the Trace Logger's while a profile runs. CPU breakpoints stop the game
  whether or not a window is open.
- The inspection panels are **read-only**: opening, closing, or
  interacting with them never advances emulator-visible state. Snapshot
  APIs are designed so the inspection methods only peek; the determinism
  contract (same seed + ROM + input ⇒ bit-identical framebuffer) holds
  whether the panels are open or closed. The separate editing tools (hex
  write mode, the assembler, the header editor) do mutate state, but only
  on an explicit write.
- The panels redraw once per emulated frame. Heavy panels (Patterns,
  Nametables, OAM grid, hex viewers) are bounded — pattern textures are
  cached and refreshed in place; the hex viewer reads exactly 256 bytes
  per redraw.

## Advanced debug tools

Beyond the core inspection panels above, RustyNES carries a Mesen2-class
set of debugging and authoring tools, reachable from the **Tools** and
**Debug** menus:

- **Breakpoints and watchpoints** — execute / read / write breakpoints,
  with full expression and conditional support.
- **Hex editor** — the Memory panel's write mode, for editing RAM live.
  Since v3.7.0 its PRG-ROM and CHR-ROM views (by offset in the ROM image)
  edit the cartridge's ROM while the game runs. Each edit is recorded, and
  **Save patch...** writes them as a `.bps` patch, plus a `.pins.toml`
  sidecar for any RAM pins. **Reset edits** puts the clean bytes back. ROM
  edits are refused during netplay, movie playback or recording, TAStudio
  and RetroAchievements hardcore, and a movie cannot start recording while
  the ROM has unsaved edits. See
  [`docs/live-patch-recorder.md`](../live-patch-recorder.md).
- **RAM search** — Cheat-Engine-style value search to find variables.
- **Trace logger** — log executed instructions; **Export…** asks where to save
  them as text.
- **Event viewer** — a per-dot PPU event heatmap and per-scanline trace.
- **Callstack and step modes** — a reconstructed call stack with
  step-into / over / out, plus a memory-access counter and uninit-read
  detection.
- **Symbol-file loading** — `.sym` / `.mlb` / `.nl` symbol files and
  ca65 / cc65 `.dbg` source maps.
- **Inline 6502 assembler** — assemble and patch instructions in place.
- **iNES / NES 2.0 header editor** — edit the cartridge header (mapper,
  submapper, region, mirroring) live.
- **Palette / nametable / CHR / OAM editors** — graphical editors that can
  write back into PPU memory.
- **Memory compare** — diff two snapshots to track what changed.
- **TAStudio** (**Tools → Movies → TAStudio**) — the piano-roll TAS
  editor (see [Controls → TAS
  movies](./controls.md#tas-movies-record-and-playback)). Since v3.8.0 its
  branches form a tree: **Branch** forks the current timeline, each branch
  remembers the one it came from and can carry a name, **Diff** compares a
  branch's input with the working timeline frame by frame, and **Merge
  frames** copies a range of input frames from a branch into the working
  timeline. The same is scriptable from Lua (`tastudio:addbranch`,
  `diffbranches`, `mergebranch` and others). Projects are saved as
  `.rnmproj` version 3: older projects still load, but an older RustyNES
  cannot open a version-3 file.

These are aimed at homebrew developers and TAS authors; you never need
them to play a game.

## Pixel Provenance

**Tools → Analysis → Pixel Provenance** answers "why is this pixel this colour?" for any
pixel on screen, all the way back to the code that caused it.

How to use it:

1. Open **Tools → Analysis → Pixel Provenance**.
2. Tick **both** checkboxes — *Per-pixel provenance* and *Write attribution*.
   They are independent and both default off: the first records which bytes
   produced each pixel, the second records which instruction wrote those bytes.
   You want both for the full chain.
3. Let the game run at least one frame.
4. **Click any pixel on the game view**, or type coordinates into the X/Y boxes.

You then get, for that pixel: the PPU dot and scanline that emitted it; whether
the background, a sprite, or the backdrop won; the palette address and entry; the
nametable, attribute and pattern addresses of the tile actually on screen; and —
for each of those bytes — the program counter and CPU cycle of the instruction
that last wrote it. If you have loaded a `.dbg` source map, you also get the
source file and line.

If the panel has nothing to show it tells you which kind of nothing: not armed,
nothing recorded for that pixel yet, or off-screen. Clicking a black letterbox
bar pins nothing, by design.

Things worth knowing:

- **Arming costs memory, not accuracy.** Both stores are output-only. The
  framebuffer, the audio and every cycle count are bit-identical whether they are
  armed or not.
- **A power-cycle or loading a save state clears the records**, because the
  restored bytes were not written by anything the current session ran. Run-ahead
  does *not* clear them — you get the frame you are looking at.
- **CHR (pattern) bytes have no attribution row.** They are mapper-owned, so a
  byte offset is not a stable identity across a bank switch. The panel reports
  which bank supplied them instead.
- **Sprites have no OAM attribution row.** The PPU does not keep the primary OAM
  index at emit time, so naming a writer would risk naming a different sprite's.

> **Fixed in v2.3.6.** In v2.3.2 through v2.3.5 this panel returned an empty
> report for almost everyone: run-ahead (on by default) erased the record before
> the panel could read it, and clicking a pixel was never wired up. If you tried
> it on an older build and nothing happened, that was the bug, not your setup.

## See also

- [Controls](./controls.md) — full rebind flow
- [Display and audio](./display-and-audio.md) — NTSC filter, fps targets
- [Troubleshooting](./troubleshooting.md) — what to look at when fps reads wrong
