# 14. HD-pack `<condition>` gating and `<background>` regions

Date: 2026-06-16

## Status

Accepted (v1.3.0 Workstream E1).

## Context

The v1.2.0 HD-pack loader (ADR 0013's sibling; behind the default-off `hd-pack`
feature) handled only **unconditional** Mesen `hires.txt` tile replacement:
`<scale>` / `<patternTable>` / CHR-hash `<tile>` rules. (Note: the original
`<tile>` grammar this and the v1.3.0 condition work parsed was an *invented*
`hash,image,x,y[,condition]` form that no real Mesen pack uses; **ADR 0018**
replaced it with the real Mesen layout — `[Cond1&Cond2]`-prefixed conditions and
a `bitmapIndex,tileData,palette,x,y,brightness,defaultTile` tile line keyed on
the CRC-32 of the 16 CHR `tileData` bytes. The condition-snapshot architecture
below is unchanged.) Two Mesen capabilities were explicitly deferred:

1. **`<condition>` gating** — a `<tile>`/`<background>` rule that only applies when
   a runtime predicate holds (a memory-address compare, a frame-number range, a
   sprite mirror/palette match).
2. **`<background>` region replacement** — substituting a full image region rather
   than per-CHR-tile.

The hard problem for conditions is *where the predicate reads its memory*. RustyNES'
render path copies the framebuffer under a **brief** `Arc<Mutex<EmuCore>>` lock and
then composites/presents with the lock **not** held (`nes = None` in the present
branch — see `docs/frontend.md`). So the HD compositor cannot read live `Nes`
memory while it runs. Reading emulator memory off-lock would also be a determinism
and data-race hazard.

## Decision

> **Historical note (added 2026-12-21; the text below is unchanged).** The
> decision below names a Mesen2 source identifier
> (`HdScreenInfo::WatchedAddressValues`). It is kept as a disclosed historical
> fact about how this work was done in 2026-06, not as a method: reading a
> reference emulator's source is forbidden today
> ([`docs/ai-emulator-provenance-guardrails.md`](../ai-emulator-provenance-guardrails.md),
> [`docs/agents/provenance-firewall.md`](../agents/provenance-firewall.md)).
> Hardware and file-format behaviour is now taken from public documentation and
> black-box output only.

Mirror Mesen2's `HdScreenInfo::WatchedAddressValues` model: **snapshot only the
finite set of watched addresses once per frame, at produce time, under the lock**,
then evaluate conditions against that snapshot during the lock-free composite.

- The parser (`crates/rustynes-frontend/src/hdpack.rs`) gains `ConditionKind`
  (`MemoryCheck`, `MemoryCheckConstant`, `FrameRange`, `HMirror`, `VMirror`,
  `SpritePalette`), a name→index resolver for `<tile>`/`<background>` rules that
  reference a condition (AND-joined when multiple), and `<background>` parsing into
  `BackgroundRegion`. Memory addresses use Mesen's `PPU_MEMORY_MARKER = 0x8000_0000`
  (bit 31) to select PPU- vs CPU-space.
- `HdPack::watched_addresses()` returns the union of addresses referenced by all
  parsed memory conditions. The frontend's produce path (`app.rs`, under the emu
  lock) fills a `WatchedMemory` map via **read-only, side-effect-free** peeks
  (`Nes::cpu_bus_peek` / `peek_ppu`) for exactly those addresses, into
  `present_watched_mem`, which is handed to the compositor.
- `HdCompositor::eval_condition` evaluates `(watched[addr] & mask) <op> value` for
  memory checks, the current frame counter for `FrameRange`, and the per-pixel
  `HdTileSource` (mirror/palette) for the sprite predicates. Tile substitution and
  `<background>` blits are gated on their condition(s); an unresolved condition
  fails **closed** (rule does not apply).

## Consequences

- **Determinism-safe.** The snapshot is a read-only view of already-deterministic
  state taken under the lock; nothing in the core changes. With `hd-pack` off the
  shipped / wasm / `no_std` builds are byte-identical (the E1 code + the produce
  snapshot are `#[cfg(feature = "hd-pack")]`-gated). AccuracyCoin / the oracle are
  untouched.
- **Lock-correct.** No emulator memory is read during the lock-free composite; the
  watched-address set is finite (only what the pack references), so the per-frame
  snapshot cost is negligible and proportional to the pack, not to RAM size.
- **Not full Mesen parity.** Implemented: memoryCheck(Constant), frameRange,
  hmirror/vmirror, sprite-palette, full-image/region backgrounds, and (as of
  v1.8.9) the spatial predicates `tileNearby` / `spriteNearby` and the position
  checks `positionCheckX/Y` + `originPositionCheckX/Y`. The spatial set reuses the
  existing per-pixel `HdTileSource` telemetry: the cell position is the array
  index, and `tileNearby` / `spriteNearby` look up a relative cell in the same
  per-frame slice — no new PPU telemetry, so the byte-identity stance is unchanged.
  As of **v1.8.9** `HdTileSource` carries the packed Mesen `PaletteColors` (and the
  absolute CHR-ROM tile index), so `tileNearby` / `spriteNearby` palette matching
  and the absolute-coordinate `tileAtPosition` / `spriteAtPosition` (index +
  optional palette) are now implemented in `parse_spatial` / `eval_condition`;
  multi-sprite `Sprite[4]` telemetry lets `spriteAtPosition` match a sprite a
  higher-priority background occludes. `<fallback>` tiles,
  `<options>disableOriginalTiles`, the alpha-blend / brightness / blend-mode /
  `<overscan>` / parallax-scroll / grayscale+emphasis compositor, and the full
  `$4100-$4106` HD-audio register file also landed in v1.8.9. The final two forms
  — the 32-char tile-DATA-hash (CHR-RAM content) form of `tileNearby` /
  `tileAtPosition` (via a gated per-cell content-hash precompute) and `<addition>`
  (a gated post-pass) — landed too, so the supported set now has **no remaining
  unimplemented Mesen2 HD-pack form**. None of this changed the snapshot
  architecture, and the additions are gated so existing packs stay byte-identical.
- **HD audio landed in v1.6.0 "Studio" Workstream H** (the biggest remaining
  Mesen2 gap). The `hires.txt` `<bgm>` / `<sfx>` declarations are parsed in
  `hdpack.rs`; `src/hd_audio.rs` decodes their OGG tracks (pure-Rust `lewton`,
  pulled only by `hd-pack`) and an `HdAudioMixer` sums the selected track into
  the drained APU buffer **in place** in the FRONTEND audio path, gated on the
  `$4100` HD-pack audio-control register. The same determinism stance as the
  visual path holds: the mixer reads only a side-effect-free `$4100` peek of the
  already-produced bus state and never touches core synthesis or the
  deterministic per-frame audio buffer, so AccuracyCoin and the audio oracle are
  unchanged and the audio is byte-identical with no audio pack loaded / the
  feature off. The `$4100` selection is best-effort (RustyNES does not intercept
  the register write, so the frontend reads it back and edge-detects); folder
  packs are supported, `.zip`-pack audio + the full `$4100`..`$4106` Mesen state
  machine are future extensions. Audible playback is a maintainer manual-check
  (no audio device in CI); the parse / trigger-edge / mixer buffering are
  unit-tested.
- HD-pack remains an **output-only**, default-off, native-oriented feature; the
  per-pixel HD-pack debug inspector (to trace which condition gated a substitution)
  is tracked as a future devtools item (v1.4.0 plan, Workstream D).
