# iOS / iPadOS host (`rustynes-ios` + the SwiftUI app)

The iOS / iPadOS application is a thin **native SwiftUI shell** over the
byte-identical Rust core, introduced by **v1.9.0 "Sunrise"** (the foundation
slice of the v1.9.0 -> v1.9.9 TestFlight train; see
`to-dos/archive/plans/v1.x/v1.9.x-ios-train-plan.md`). It is the Apple analogue of the Android
host: **one core-binding layer (`rustynes-mobile`), two platform shims
(`rustynes-android`, `rustynes-ios`).** This doc is the implementation spec for
the iOS side; it is the **spec**, not history — update it in the same PR as a
code change. The authoritative per-release status lives in `docs/STATUS.md`.

> **Current state (checked 2026-12-20, v3.8.0).** The channel is TestFlight,
> but no build is published: the App Store Connect and fastlane match signing
> secrets are not provisioned, so `ios.yml` builds the app for the Simulator
> and skips the upload. Build it from source (`ios/README.md`). No store
> listing exists (ADR 0035). The Swift is compiled by CI's Simulator build and
> has not run on a device for the features the run-sheet rows below name. The
> v3.8.0 core changes reach the app through the bridge with no app change: the
> VRC7's FM sound, and four-screen cartridges whose header says so. Not on the
> app: the desktop's two v3.8.0 emulation switches (the late 2A03's repeated
> sample fetch, the MMC5A), and ghost racing. A hand-set `FourScreen` for a
> cartridge whose header lacks the mark came to the app in v3.8.2 (Settings, "Four
> screens (this game)"; `docs/android.md` has the rule, shared with Android).

## Architecture — the determinism boundary holds

![Blueprint drawing RNE-MOB-001, "RustyNES v3.8.0 - one core, two phone apps": the ios/ SwiftUI app reaches rustynes-mobile through UniFFI-generated Swift (NesController) and rustynes-ios through the C ABI header rustynes_ios.h; rustynes-ios draws with wgpu to Metal and plays through a CoreAudio sink (cpal) and is built as librustynes_ios.a; the Android Compose app does the same through UniFFI-generated Kotlin and JNI into rustynes-android; both platform crates use rustynes-gfx-shaders and depend on rustynes-mobile, the shared bridge, which drives rustynes-gamedb, rustynes-netplay, rustynes-script, rustynes-ra (with rustynes-cheevos) and rustynes-hdpack over rustynes-core, no_std plus alloc and deterministic](images/android/shared-core.svg)

*Drawn by agy from a fact sheet checked against the code
(`images/android/src/`); the full description is in
[`android.md`](android.md#architecture).*

<!-- Diagram source: images/ios/app-layers.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/ios/app-layers-dark.svg"><img src="images/ios/app-layers-light.svg" alt="The iOS app&#x27;s layers: inside ios/, the SwiftUI app (RustyNESApp, ContentView, MetalGameView, ROMLibrary, SettingsView, TouchControlsOverlay, GameControllerManager, AudioSession) drives the core through NesController, the UniFFI-generated Swift, into rustynes-mobile, the UniFFI bridge; and reaches the hot glue through the C ABI header rustynes_ios.h into rustynes-ios (wgpu to Metal, cpal CoreAudio), which depends on rustynes-mobile; rustynes-mobile drives rustynes-core (no_std plus alloc, byte-identical)"></picture>

- **The chip stack + the emitted-frame/sample contract are never touched.** All
  iOS work is platform shell. The desktop / native / `no_std` / wasm builds stay
  **byte-identical**, **AccuracyCoin 147/147** (v3.8.0, `docs/STATUS.md`) holds on host CI, and the
  determinism contract (same seed+ROM+input => bit-identical framebuffer+audio on
  ARM) is preserved — so desktop <-> Android <-> iOS save portability (and, once
  it lands, netplay cross-play) stays valid. The iOS app consumes the same `Nes`
  snapshot/output the oracle validates.
- **The typed control surface is UniFFI, not hand-written.** `rustynes-mobile`'s
  `#[uniffi::export]` surface (`NesController`: `runFrame() -> Data`,
  `drainAudio() -> [Float]`, `setButtons(port, mask)`, `saveState`/`loadState`,
  `reset`/`powerCycle`, region/mapper/identity queries, plus the movie / HD-pack /
  RA / netplay methods) is generated for Swift exactly as it is for Kotlin. The
  SwiftUI app drives the emulator through that generated `NesController` class.
- **`rustynes-ios` adds only the hot glue UniFFI cannot express**, reached over a
  small hand-written C ABI (`crates/rustynes-ios/include/rustynes_ios.h`): the
  Metal surface lifecycle (Workstream B) and the CoreAudio sink (Workstream C).
  It is the iOS analogue of the Android `jni_glue`.

The crate graph behind that picture, shared with Android (an arrow points to
what a part uses; drawn for [`android.md`](android.md), where its caption is):

<picture><source media="(prefers-color-scheme: dark)" srcset="images/android/mobile-bridge-dark.svg"><img src="images/android/mobile-bridge-light.svg" alt="Crate graph of the mobile apps at v3.8.0: the SwiftUI app uses rustynes-mobile through UniFFI-generated Swift and rustynes-ios through the rustynes_ios.h C header; the Compose app uses rustynes-mobile and rustynes-android; both platform crates depend on rustynes-mobile and rustynes-gfx-shaders; rustynes-mobile depends on rustynes-core, rustynes-gamedb, rustynes-netplay, rustynes-script, rustynes-ra and rustynes-hdpack"></picture>

## `rustynes-ios` crate (`crates/rustynes-ios/`)

`crate-type = ["lib", "staticlib"]`. The `staticlib` is the per-arch `.a` the app
links; a Rust `staticlib` is **self-contained** (it bundles every rlib dependency,
so `librustynes_ios.a` carries `rustynes-mobile` + `rustynes-core` too — the
xcframework links one archive). The `lib` output keeps the host build
(`cargo build --workspace`) green so CI lints the crate: **every iOS-specific
symbol is `#[cfg(target_os = "ios")]`**, so on a Linux/macOS *host* this compiles
to a near-empty shell with no Metal / CoreAudio code. The real archive is built
against `aarch64-apple-ios` / `aarch64-apple-ios-sim`.

| File | Role |
|---|---|
| `src/lib.rs` | Host-safe `core_version()` + the `#[cfg(target_os = "ios")]` module gate. |
| `src/gfx_metal.rs` | Workstream B: `MetalGfx` — wgpu->Metal blit from a `CAMetalLayer`, 8:7-PAR letterbox, the shared CRT / NTSC / Bisqwit pipelines. Byte-for-byte the Android `gfx.rs` minus the window handle. |
| `src/audio.rs` | Workstream C: `AudioSink` — a cpal CoreAudio output stream fed by a lock-free SPSC ring (mono core samples -> device channels; silence on underrun). |
| `src/ffi.rs` | The `extern "C"` seam (gfx init/resize/render/set_filter/set_index_frame/destroy + audio new/push/sample_rate/pause/resume/destroy), opaque `*mut` handles. |
| `include/rustynes_ios.h` | The C header the Swift bridging header `#include`s and the xcframework packages. |

`unsafe` is confined to this crate + the FFI glue, each site with a `// SAFETY:`
note (the same exemption `rustynes-cheevos` / `rustynes-frontend` /
`rustynes-android` take); `#![allow(unsafe_code)]` keeps the workspace pedantic /
nursery clippy gates otherwise on.

### Metal surface — the one platform difference from Android

wgpu 29's public `SurfaceTargetUnsafe` had **no** `CoreAnimationLayer` variant.
wgpu 30 adds one (behind `cfg(metal)`); the shim keeps the `UiKit` path below,
which is the one that has run on devices, rather than switch uncompiled.
The shim builds a surface from the **`UIView` pointer** (the SwiftUI `MTKView`, a
`UIView` whose backing layer is a `CAMetalLayer`) via a raw-window-handle 0.6
`UiKit` handle:

```rust
let raw_window = RawWindowHandle::UiKit(UiKitWindowHandle::new(view_nn.cast()));
let target = wgpu::SurfaceTargetUnsafe::RawHandle {
    raw_display_handle: Some(RawDisplayHandle::UiKit(UiKitDisplayHandle::new())),
    raw_window_handle: raw_window,
};
let surface = unsafe { instance.create_surface_unsafe(target) }?;
```

wgpu-hal reads `view.layer` and drives Metal — **no `objc2` dependency** is
needed. Everything downstream (device/queue, the three shader pipelines, the
`CurrentSurfaceTexture` acquire, `Lost`/`Outdated` reconfigure-and-skip) is
identical to the Android renderer and the desktop frontend; the WGSL is the shared
`rustynes-gfx-shaders` crate (single source of truth across all three platforms).

### Audio — cpal owns the stream, Swift owns the session

`AudioSink` opens a cpal CoreAudio output stream (cpal 0.18 builds for
`aarch64-apple-ios` out of the box) fed by a lock-free SPSC ring; the cpal
callback drains the ring, fanning each mono APU sample out to the device's
channels and emitting silence on underrun. **`AVAudioSession`** (category
`.playback`, activation, interruption / route-change / silent-switch handling) is
configured **Swift-side**; on an interruption / scene-background the app calls
`rustynes_ios_audio_pause` and pauses the emulator, so there is no special
teardown. The ring and rate control are a frontend resampler stage — the **core
samples are untouched**, so the audio oracle and cross-device save portability
are preserved.

**v2.7.4 (frontend audit IOS-02 / 03 / 08 / 09).** The ring, rate control and
channel fan-out live in the host-tested `src/audio_ring.rs`; `audio.rs` keeps
only what needs cpal.

- **Dynamic rate control.** A 4-tap Hermite resampler on the producer side,
  steered by the ring's fill (±1%, the desktop's law), holds the queue at a
  **50 ms** target. Before, there was none: the queue went wherever the host and
  audio clocks drifted, up to its 250 ms cap. Playback starts only once the
  target is queued, and waits for it again after an underrun, so a gap is one
  gap rather than a crackle.
- The callback drains a whole buffer per index load and store, not one sample
  at a time, into a buffer allocated once; extra channels get the centre average
  rather than the left image.
- **A dead stream is reported.** A fatal cpal error (device gone, audio service
  lost, or a media-services reset) sets a flag the app polls through
  `rustynes_ios_audio_is_invalid`, and the app then rebuilds the sink.
- `scripts/ios-host-typecheck.sh` (run in CI's lint job) compiles the real
  `audio.rs` and `ffi.rs` on Linux against the real cpal, with only the Metal
  renderer stubbed. Before v2.7.4 nothing on a pull request compiled either
  file; only the tag-triggered `ios.yml` did. Since v2.9.3 it also
  `cargo check`s the real `gfx_metal.rs` against the workspace's wgpu (its
  dependencies are all platform-neutral), so a wgpu API change there fails a
  pull request instead of the release build. That is a compile check only: no
  Metal surface is created, so rendering still needs a device.

### v2.7.4 host fixes (frontend audit IOS-*, MOB-05, MOB-09)

- **Battery saves** (`BatterySave.swift`): `Application Support/RustyNES/battery/<rom-sha256>.sav`,
  the desktop's and Android's rules (battery bit only; size checked before
  reading; a wrong-size file never loaded or overwritten; atomic writes, durable
  from v3.6.0 through `DurableWrite`). Loaded
  before the first frame, compared once a second, written on close, on a game
  switch, and inside a background task when the app backgrounds.
- **Background tasks** (`BackgroundTask.swift`, IOS-04): CloudKit uploads and the
  background battery save run inside a UIKit background task that always ends,
  including from its expiration handler (an unended task gets the app killed).
- **CloudKit** (IOS-04, IOS-10): a local slot newer than iCloud's is re-uploaded
  instead of being marked synced; an upload never overwrites a newer server copy
  and saves with `.ifServerRecordUnchanged`, so a concurrent write from another
  device fails the save rather than being lost; the per-record save result is
  checked.
- **Audio session** (IOS-08): a media-services reset re-configures the session
  and rebuilds the sink, and the core also rebuilds a sink that reports its
  stream dead. An unplugged headset pauses as its own reason, cleared by the
  next menu close (it used to stay frozen until a background / foreground cycle).
- **Gestures** (IOS-05): the bottom-edge system gesture is deferred and the home
  indicator hidden while playing.
- **Thermal state** (IOS-11): at `.serious` / `.critical` the video filter is
  suspended until the device cools.
- **Going to the background (v3.8.3).** The app asks for time and waits for a disk write
  that is under way or queued, whatever else there is to save; the achievements' progress
  is kept too. What comes from iCloud replaces a slot only if the slot is still what the
  comparison saw.
- **Netplay's picture (v3.8.3)** is the core's own, by the way every picture goes, so
  the palette, the emphasis bits and the composite filter are those of a game played alone.
- **Netplay** (MOB-09): host-name resolution (join, room codes) runs off the
  main actor.

None of this is compiled on this project's Linux machines; it is on the
maintainer's device checklist for v2.7.4. The Rust side is type-checked on
Linux by `scripts/ios-host-typecheck.sh`.

## The SwiftUI app (`ios/`)

A checked-in **XcodeGen** spec (`ios/project.yml`) generates the `.xcodeproj`
(more maintainable + reviewable than a hand-authored `.pbxproj`; CI runs
`xcodegen generate` before `xcodebuild`). The app target links the
`RustyNESFFI.xcframework` as **"Do Not Embed"** (a static xcframework is linked,
not embedded/signed) plus the system frameworks Metal / MetalKit / GameController /
AVFoundation / UIKit, and includes the generated `Generated/RustyNESCore.swift`
(the UniFFI Swift bindings) and the `RustyNES-Bridging-Header.h` (`#include
"rustynes_ios.h"`).

- **Game surface (`MetalGameView`):** a `UIViewRepresentable` hosting the
  `MTKView`. A `CADisplayLink` drives the loop: each tick `nes.runFrame()` ->
  `rustynes_ios_gfx_render(...)` and `nes.drainAudio()` ->
  `rustynes_ios_audio_push(...)`. The drawable size comes from the view; a
  bounds/scale change calls `rustynes_ios_gfx_resize`. **v2.7.4 (audit IOS-01):**
  the link asks for exactly 60 Hz (it was 60-120, preferring 120), and when it
  runs at ~60 Hz the loop runs exactly one console frame per vsync -- display
  sync, as on the desktop -- so no frame is doubled or dropped. The core then
  runs 0.16% below the console's 60.0988 Hz, which the sink's rate control
  absorbs. On any other refresh, and since v3.8.3 for a PAL or Dendy game at 60 Hz
  too, a wall-clock accumulator at the game's own rate decides which refreshes bring a
  frame (`FramePacer` in `rustynes-mobile`, tested there). Those games ran at 60 frames a
  second until then. The view is keyed to its core (`.id`), so a ROM opened from
  another app while one runs gets a fresh view rather than a frozen one.
- **Input:** the on-screen pad and a `GameControllerManager` (`GCController`
  discovery) both converge on the same `setButtons(port, mask)` late-latch as
  desktop / wasm -> TAS / netplay identical. **(v1.9.2)** the pad is a `UIView`-backed
  **multi-touch** responder (`touchesBegan/Moved/Ended` over all active touches,
  replacing the v1.9.0 single `DragGesture` so simultaneous distant presses
  register), NES-001-styled and sized from the available geometry (iPhone / iPad /
  split-view / Stage Manager); the GameController path handles **P1-P4** with a
  persisted remap model; optional **Core Haptics** (off by default) gives light
  press feedback. All of it still funnels through the one per-port bitmask, so the
  determinism contract is untouched.
- **A game that cannot be saved is not closed over the player's head (v3.8.4).** Before a game
  goes back to the library or makes room for another one, everything the app keeps of it is
  written and waited for: the battery save, the disk, the memory shared by the Datach's games
  and the achievements' progress. If one of these fails the game stays open, an alert says what
  failed and why. The saves are tried again every second, the progress of the achievements
  when the app goes to the background and at the next attempt to close. "Close and lose the progress"
  ends it. When iOS ends the app nobody can be asked; what can be written is written as the app
  goes to the background. Android does not ask yet: it refuses to open the same game, or
  another Datach game, over a failed save, but closes a game and says afterwards what was lost
  (`T-ANDROID-CLOSE-UNSAVED`).
- **ROM import (`ROMLibrary`):** `UIDocumentPicker` / `.fileImporter` /
  share-sheet, security-scoped, copied into `Application Support/RustyNES/roms/`
  keyed by the core's ROM identity (the desktop save-identity scheme; see the
  v2.9.9 key migration below). **Never bundle commercial ROMs.**
- **Per-game keys are the core's ROM identity (v2.9.9, NF-21).** The library,
  battery saves, save-state directories, per-game overrides and the RA progress
  sidecar are keyed by `NesController.romIdentity()` (`EmulatorCore.romIdentity`):
  `Nes::rom_sha256` as hex, the bytes after the 16-byte iNES header of the
  UNPACKED image (the whole image for FDS, NSF and UNIF). The importer computes it
  with `romIdentityOfFile` (`RomIdentity.identityHex`), which needs no FDS BIOS.
  Until v2.9.9 the key was `RomIdentity.sha256Hex` of the whole file, header and
  `.zip` container included, so two dumps differing only in their header did not
  share saves and a re-zipped ROM lost them. `AppModel.openGame` moves a
  pre-v2.9.9 entry once, library first (`ROMLibrary.rekey`: the ROM copy is
  written under the new key, read back and compared, the index saved, and only
  then the old file removed; when the index cannot be saved the key is rolled
  back, the copy dropped and the old file kept), then `battery/<k>.sav`, every
  file in `states/<k>/` and `ra-progress/<k>.bin` (`RomKeyMigration.migrateFiles`),
  then the override (`GameOverrides.rekey`). The rules are Android's
  (`RomKeyMigration` in `Persistence.kt`, pinned by `RomKeyMigrationTest`): a
  store moves only into an empty key, a key holding DIFFERENT bytes is never
  overwritten (the old copy stays), a key already holding the SAME bytes is a
  move an earlier run left half done (the old copy goes, see below), a file counts as moved only once its original is gone, and when
  the library entry cannot move nothing else does. **A partial move is
  retried:** the rekeyed entry records the old key (`LibraryEntry.pendingLegacyKey`,
  written in the same index save), every open of an entry carrying it re-runs the
  file and override moves, and the marker is cleared only when nothing is
  pending. A run that copied a file but could not remove the original finishes
  the move next time (an identical copy under the new key is a duplicate, so the
  original goes). Re-importing a pre-v2.9.9 file returns its old entry rather
  than adding a second; if that entry's ROM file is missing, the copy just
  imported is kept as the only one and the entry is pointed at it, marked. **Not migrated:** CloudKit save-state
  records (`state-<k>-<n>`), which the next upload writes under the new key.
  **Compiled, not run on a device:** the iOS workflow built every Swift source
  for the Simulator on `c0b04195`, the review-round head (run 37242884341,
  `BUILD SUCCEEDED`); the behaviour is device rows M5-M7 of
  `docs/mobile-v2.9.3-run-sheet.md`.
- **Storage + lifecycle:** `.rns` save-states + SRAM in the sandbox (the format is
  platform-independent -> cross-device save portability); SwiftUI `ScenePhase`
  pauses the loop / audio and drops the drawable on background, rebuilding on
  foreground. `PrivacyInfo.xcprivacy` declares no data collected.

### Creator / power tools (v1.9.9 "Workshop")

The final iOS TestFlight release before the v2.0.0 core rewrite adds a
creator/power-tools set. Every piece is **additive / opt-in** and forwards to
existing core APIs through additive `rustynes-mobile` bridge functions, so with
the tools unused the app behaves as v1.9.8 and AccuracyCoin holds 139/141 (the
determinism contract is untouched; the two newest upstream PPU tests are known gaps).

- **Cheats (`CheatsView`, in-game pill menu):** add / remove / clear / list Game
  Genie codes (the core's own cheat engine applies them live to PRG reads,
  exactly like the desktop) plus a raw-RAM editor that pokes / peeks a CPU-RAM
  byte (`$0000-$1FFF`) through the existing `poke_ram` / side-effect-free `peek`
  paths. No per-frame mutation is added, so an empty cheat set is byte-identical.
- **Read-only debugger inspector (`DebuggerView`), gated OFF the App-Store
  build** via `BuildChannel` (the FOSS / TestFlight channel only, ADR 0027): a
  CPU register view (`cpu_snapshot`), a disassembly around the PC
  (`rustynes-cpu`'s `disassemble_at` over a bounded byte window), and a CPU-RAM
  hex view (`peek`). All observational (never advances / mutates the core); a
  single "Step" advances exactly one frame while the inspector holds the emulator
  paused. Optional `.sym` / `.mlb` / `.nl` symbol files annotate the disassembly
  (parsed host-side in `SymbolMap.swift` — the core exposes no symbol API and the
  mobile bridge does not depend on the frontend's parser).
- **Touch TAStudio piano-roll (`TAStudioView`):** a frame-by-frame P1 input table
  (8 button columns). "Play" injects the table one mask per frame through the
  existing bridge (`setButtons` + `runFrame`, deterministic); "Save .rnm" arms
  the core's recorder (`movie_record_from_power_on`) and replays the table so the
  captured input is written to a real native `.rnm` movie. No movie-editing API
  is added to the core.
- **Foreign movie import (`MoviePanelView` + `UIDocumentPicker`):** FCEUX `.fm2`,
  BizHawk `.bk2`, Nestopia `.fcm`, Famtasia `.fmv`, and VirtuaNES `.vmv` are
  transcoded to a native `.rnm` for the loaded game (the bridge calls the core's
  `import_fm2` / `import_bk2` / `import_fcm` / `import_fmv` / `import_vmv`,
  serialising the result), then saved + played via the existing movie surface.
  Malformed files error gracefully (bounds-checked; the `.bk2` ZIP member
  extraction caps member sizes), never crash.
- **Host audio-depth DSP (Settings -> "Audio depth"):** an **output-only** stereo
  enrichment stage (5-band EQ, pan, Schroeder reverb, headphone crossfeed) ported
  from the desktop frontend, applied in the CoreAudio callback *after* the core's
  mono master is drained — never in the synthesis. It lives in the host-safe
  `crates/rustynes-ios/src/audio_dsp.rs` (unit-tested on the host build) and is
  wired into the cpal sink (`audio.rs`) over a lock-free atomic config mailbox. A
  disabled / flat / centered config is a **bit-exact passthrough**, so the audio
  oracle and save portability are preserved.

### The mobile extras (v3.7.0) — compiled by the CI Simulator build; not run on a device

The first compile was the iOS workflow's Simulator build of `feat/v3.7.0`
(run 42950085751, 2026-11-11, Xcode 26): `BUILD SUCCEEDED` for the app and the
`RustyNESWidget.appex` extension, unsigned, with `BoxArt.swift`,
`ExternalDisplay.swift` and the widget sources compiled. It proves the code
builds, not that it works: the run-sheet rows below are still the test.

- **The bridge (`rustynes-mobile`'s `extras` module).** The desktop's 20-band
  graphic EQ (`rustynes-frontend/src/eq.rs`) and its Game Genie code database
  (`genie_db.rs` and its three TSV catalogs) are compiled into the bridge from
  the desktop's own source files (`#[path]` modules in `lib.rs`), not copied, so
  one fix reaches the desktop, Android and iOS together. The EQ runs on the
  drained host-rate samples (`drain_audio` / `drain_audio_bytes`), an output
  stage like the desktop's: a flat bank (the default) installs no filter and the
  samples are bit-identical, which the bridge's host tests compare bit for bit.
  The gains (`set_equalizer_gains`, 20 values, clamped to +/-12 dB, non-finite
  taken as 0) persist across `load_rom`, re-voiced at its sample rate. The code
  database matches a ROM on its header-excluded and full-file CRC32s, taken from
  the bytes the host passed before `correct_rom` rewrites a header;
  `cheat_database_codes` lists, `cheat_add_genie` (unchanged) enables, so
  validation and the hardcore refusal are the existing ones. The core keeps one
  active code per address, so a second code for an address replaces the first.
- **The per-game picture corrections (ADR 0051, `T-MOBILE-GAME-CORRECTIONS`).**
  `set_game_corrections_enabled(false)` is the desktop's `[enhancements]
  disable_game_corrections` and libretro's `rustynes_game_corrections =
  disabled`: *Rad Racer* is drawn as the hardware draws it. The setting persists
  across loads and applies at once, except while a movie or a netplay session
  holds the console's options (`HardwareOptions`, carried in `.rnm` format 8 and
  the netplay digest); a change then lands on the first single-player frame
  after the session ends. Gate: `extras::rad_racer` under `--features
  commercial-roms` drives a real dump (`tests/roms/external/mapper-001-MMC1/Rad
  Racer.nes`, never committed) through the bridge and matches every frame of
  1,101 against a bare core with the correction set by hand, both ways.
- **The chip revisions (v3.8.2, `T-MOBILE-CHIP-REVISIONS`).** `set_dmc_unexpected_reload`
  and `set_mmc5a` are the desktop's two `[emulation]` keys of those names: the late 2A03's
  repeated sample fetch and mapper 5's MMC5A, both off by default. They are kept across
  loads and applied like the picture corrections above: at once, or after the movie or
  netplay session that holds the options. Netplay peers must have the same setting.
  Gate: `extras::the_chip_revisions_are_the_players`.
- **Box art** (`BoxArt.swift`, D24 row 1): "Find box art" in a library tile's
  context menu fetches a cover from libretro-thumbnails. The URLs come from the
  bridge (`box_art_candidate_urls`, host-tested), which applies Android's
  `BoxArt.kt` rules, so both apps find the same cover for the same file name.
  Capped at 2 MiB, must decode as an image, cached through `DurableWrite` as
  `boxart/<sha>.png` in the App Group container (Application Support when the
  group is not provisioned). Nothing is fetched unless the player asks.
- **The home-screen widget** (`RustyNESWidget/`, target `RustyNESWidget` in
  `project.yml`, a WidgetKit app extension embedded in the app): the
  last-played game's name, when it was played and its cover; a tap opens
  `rustynes://resume` (`CFBundleURLTypes` in `Info.plist`), which
  `AppModel.resumeLastPlayed` turns into `openGame`. The app writes the game to
  the App Group's defaults on every `openGame` and reloads the widget's
  timeline (`ResumeWidgetStore`). **Signing (maintainer):** the App ID
  `com.doublegate.rustynes.widget`, the App Group
  `group.com.doublegate.rustynes` on both App IDs, and a provisioning profile
  for the extension in fastlane match, before any signed build (run-sheet W1).
  The unsigned Simulator build needs none of them.
- **External display** (`ExternalDisplay.swift`, D24 row 2): on iOS 16-26 the
  system connects a `windowExternalDisplayNonInteractive` scene when a display
  attaches; `RustyNESAppDelegate` (adopted with `@UIApplicationDelegateAdaptor`)
  gives that role `ExternalDisplaySceneDelegate`, whose window shows the latest
  frame (`EmulatorCore.lastFrame`) at the 8:7 pixel aspect. The phone covers its
  picture with a "Playing on the external display" card and keeps its controls:
  the phone is the controller. **iOS 27** delivers that scene only to an app
  that registers a `UISceneAccessory`, an iOS 27 SDK API; CI builds with the
  iOS 26 SDK, so on iOS 27 the display mirrors the phone until a release built
  with the iOS 27 SDK adds it (run-sheet E4).
- **Settings:** "Equalizer" (the 20 bands; independent of "Audio depth", whose
  5-band EQ runs after it in the sink) and "Picture" (the correction switch,
  applied to each opened game). **Cheats:** a "Code database" section lists the
  game's catalogued codes as toggles over the existing add / remove calls.
- **`ios_source_audit.rs`** pins the wiring of all of the above (three tests).

## Build pipeline (`scripts/build-ios-xcframework.sh`)

`rustup target add` the iOS targets -> `cargo build --profile release-mobile -p rustynes-ios`
(`release` with `panic = "unwind"`, v2.7.4, so the C-ABI panic guards are live) per arch -> `lipo` the simulator arches -> generate the Swift bindings from the
device `.a` (`cargo run -p rustynes-mobile --bin uniffi-bindgen -- generate
--library … --language swift`; rename the modulemap to `module.modulemap`) ->
assemble the headers dir (`rustynes_mobileFFI.h` + `rustynes_ios.h` +
`module.modulemap`) -> `xcodebuild -create-xcframework` -> `xcodegen generate`.
CI (`.github/workflows/ios.yml`) runs this on `macos-latest`, **never on a pull
request**, because macOS minutes bill ~10x — the host `ci.yml` remains the
accuracy / determinism authority and is never gated on a device toolchain. It
runs for a release, by hand, and on the TestFlight refresh cron described below
(dormant until the `IOS_SIGNING_READY` repo variable is set). "For a release"
means `release-auto.yml`, which calls `ios.yml` (`workflow_call`) for every
release it cuts. Its `push: tags` trigger never fires for those, because the
auto-release tag is pushed with `GITHUB_TOKEN`. So no release from v2.3.9 to
v2.9.7 built the iOS host. The call was added after v2.9.7, so every release
`release-auto.yml` cuts since then calls it. Manual dispatch remains
for an on-demand run, for example on a release branch before it merges. Each run then **compiles the Swift app** for the generic iOS Simulator,
unsigned. It is the only place CI builds the Swift target, and v2.9.7 shipped
with 24 Swift compile errors because nothing did. The run also fails if the
script modified any tracked file. `fastlane` (`match` read-only signing + `gym` + `pilot`) uploads
to TestFlight via an App Store Connect API key. The upload is **gated on the
signing secrets being present** (a "Detect iOS signing secrets" step): until they
are provisioned, the xcframework build still runs (proving the iOS host compiles)
but the TestFlight upload is **skipped with a notice (green)** rather than failing
every release tag push at fastlane's `app_store_connect_api_key` step. **(v1.9.1)**
a `schedule:` cron (the 1st of every other month, ~60-day cadence) re-builds +
re-uploads so external testers don't lapse — TestFlight builds expire 90 days
after upload.

A dormant freemium gate (`ios/RustyNES/Entitlements.swift`, added v1.9.1) was wired
app-wide but fully unlocked through the v1.9.x train. RustyNES is permanently
open-source and income-free (ADR 0035): that gate, the StoreKit 2 / RevenueCat
scaffolding it anticipated, and the `appStore` monetization build channel have
since been removed entirely — the app ships fully unlocked with no entitlement
state at all.

## App Store posture (§4.7) — feasible and precedented

Apple's April-2024 Guideline 4.7 permits retro-console emulators; **Delta**
(NES-capable) shipped and topped the App Store with user-provided ROMs, and
RustyNES is a **pure interpreter** so the no-JIT rule is a non-issue (the core is
cycle-stepped, `mlua` is interpreted, wgpu shaders are toolchain-compiled). NES
ROMs carry no encryption, so there is **no DMCA anti-circumvention question**
post-*Nintendo v. Yuzu* — but a ROM image is still a copyrighted work, so legality
rests on the user lawfully owning the ROM, which is exactly why the rule is
**user-sourced-ROMs-only, no bundling, no download path, no in-app ROM links, a
clear in-app ownership notice**. Full strategy + the distribution phasing
(TestFlight through v1.9.x; App Store + AltStore PAL deferred to **v2.1.0**, joint
with Android, after the v2.0.0 "Timebase" core rewrite — a target since retired:
as of v2.9.4 no store launch has happened, distribution is **TestFlight**, and a
free listing waits until after the v3.x hardware-verification release, which
includes the first device run) live in
`docs/adr/0027-ios-distribution-and-app-store-compliance.md` and
`to-dos/archive/plans/v2.x/v2.0.x-mobile-finalization-plan.md`.

## v1.9.x → v2.0.x status + carryovers

v1.9.0 "Sunrise" landed the **foundation**: the `rustynes-ios` shim, the SwiftUI
app, the xcframework build + tag-gated macOS CI + fastlane, and the MVP feature
set (core + Metal video + CoreAudio + touch / controller + save-states / rewind /
run-ahead / TAS-playback). The v1.9.x train then shipped the deferred connectivity
and scripting: **Lua scripting (v1.9.6), RetroAchievements (v1.9.6), and netplay
(v1.9.6/v1.9.7)** are all live (the shared bridge already exposed them, so each
reduced to SwiftUI chrome), plus iCloud save-state sync (v1.9.7) and the
Google-Play-parity polish (v1.9.8). At that point the line was **v1.9.9 "Workshop"** —
the creator / power-tools release (read-only debugger inspector, raw-RAM editor,
Game Genie codes, foreign-movie import `.fm2`/`.bk2`/`.fcm`/`.fmv`/`.vmv`, the
TAStudio piano-roll, custom palettes, HD-packs, and the audio-depth controls). The
host gates (fmt / clippy `-D warnings` / rustdoc / `no_std` / wasm) stay green and
AccuracyCoin held 139/141 across the v1.9.x line (measured on the v2.0.1 oracle
re-sync, where the two newest upstream PPU tests were known gaps), because the crate
is a host shell off-device.

**v2.0.5 "Landfall" — the iOS re-port onto Timebase.** The v2.0.x "Harbor" train
re-ports the frozen v1.9.9 line onto the **v2.0.0 "Timebase"** core (the iOS analogue
of the Android v2.0.1 re-port), so the line then stood at **v2.0.5** and AccuracyCoin
is back to **141/141** (the shipped v2.0.3 default, unchanged by this host-only cut).
v2.0.5 surfaces + localizes (**EN + ES**) the **pre-Timebase movie warning**: loading a
pre-v2.0.0 `.rnm` still replays its input, but a non-blocking notice — drained via
`EmulatorCore.drainWarnings()` → `NesController.drainWarningCodes()`, mapping
`HostWarning.preTimebaseMovie` — tells the user byte-exact framebuffer / audio
reproduction is not guaranteed across the ADR-0028 epoch change (the iOS analogue of the
Android v2.0.4 warning; the notice uses a distinct channel from the error alert). The
iOS `MARKETING_VERSION` is realigned from the frozen v1.9.x default to `2.0.5`. iOS
finalization continues **v2.0.6 → v2.0.8** (feature parity → polish + the **Xcode 26 /
iOS 26 SDK** App Store submission floor → the iOS RC); full phasing in
`to-dos/archive/plans/v2.x/v2.0.5-v2.0.8-ios-finalization-plan.md`.

**v2.0.6 "Parity" — feature parity + opt-in crash reporting.** v2.0.6 closes the v1.9.9
iOS-applicable deferral for an **opt-in crash-reporting surface** (`CrashReporter.swift`,
the iOS analogue of the Android v1.8.8 `CrashReporter`): **off by default**, **Settings →
Diagnostics** installs an uncaught-`NSException` handler that writes **local** crash logs
(app version / device / OS / exception / call stack, newest 10 kept) the user can view +
copy in-app — **nothing is uploaded**, so the "Data Not Collected" label + the
`PrivacyInfo.xcprivacy` are unchanged (EN + ES). Pure-Swift signal-based traps stay a
documented maintainer / third-party-SDK option (the same posture as Android's Crashlytics
note), and the handler re-checks the live opt-in at crash time so opting out stops new logs
at once. v2.0.6 also re-verifies the v1.9.x host features (Game Center, CloudKit save sync,
MFi controllers, capture / PiP, accessibility) against the **unchanged v2.0.0 bridge
surface** — recorded in `docs/archive/ios/ios-v2.0.6-readiness.md`.

**v2.0.7 "Trim" — polish + the App Store submission floor.** From **2026-04-28** Apple
requires every App Store Connect upload to be built with the **iOS 26 SDK (Xcode 26)** —
the *build* SDK, not the minimum OS. The tag-gated `ios.yml` now selects the newest
`Xcode_26*.app` on the runner before building the xcframework (non-breaking: it warns and
falls back on an older image, so the compile job still runs). v2.0.7 also **reconciles the
deployment target `iOS 15.0 → 17.0`**: the shell already uses `NavigationStack` (iOS 16) +
`.topBarTrailing` (iOS 17, unguarded at 12+ sites), so the prior 15.0 was never buildable —
17.0 matches the real API floor (guard those APIs first to target lower). `PrivacyInfo`
`.xcprivacy` was **re-audited** against the v2.0.6 crash reporter and needs no change (no
new data type / required-reason API — it is local-only, backup-excluded, off by default,
and `UserDefaults` is already declared). On-device Metal/ProMotion profiling + the Xcode-26
archive are the v2.0.9 carryover. See `docs/archive/ios/ios-v2.0.7-readiness.md`.

**v2.0.8 "Harborlight" — the iOS release candidate.** The final release of the iOS
finalization window stages the App Store scaffolding for v2.1.0: version-controlled **App
Store Connect listing metadata** under `fastlane/metadata/ios/{en-US,es-ES}/` (name /
subtitle / promotional text / keywords / description / release notes / URLs + copyright),
mirroring the Android `fastlane/metadata/android/` tree but namespaced under `ios/` so
`deliver` (iOS) and `supply` (Android) never collide; a **dormant App Store `release`
lane** in `fastlane/Fastfile` that stages the build + listing and **does not submit**
(`submit_for_review: false`, `automatic_release: false`) and is **not** wired into
`ios.yml` — the interim channel stays **TestFlight** (the `beta` lane) until v2.1.0; and an
**App-Review §4.7 self-audit** (`docs/archive/ios/ios-v2.0.8-readiness.md`). Screenshots + the app
preview, real-cert signing, the listing upload, and the App-Review submission are the
maintainer / v2.0.9 / v2.1.0 closeout. This closes the v2.0.5→v2.0.8 iOS finalization
window; **v2.0.9** is the joint (Android + iOS) on-device readiness pass, and **v2.1.0**
the joint store launch. *(History: that launch never happened; see the current
status above. The fastlane scaffolding remains, dormant.)*

**FDS, NSF and the Vs. `DualSystem` cabinet (v2.9.7 "Tandem").** Until v2.9.7 the
mobile bridge was iNES / NES 2.0-only. It now tells a buffer apart by its magic, as
the desktop does, and loads **FDS disk images (`.fds`)**, **NSF / NSFe music files**
and **Vs. `DualSystem` cabinets** (two consoles, two screens). The FDS BIOS
(`disksys.rom`, 8 KiB) is Nintendo IP the app never ships: the first disk that
fails with `MobileError.missingFdsBios` raises a file picker, the chosen BIOS is
kept in Application Support (`FdsBiosStore`), and every later disk boots with it.
The pill menu gains **Flip disk** (FDS), **Next track** (NSF), **Swap screen**
(cabinet: the device shows one cabinet screen at a time) and **Insert coin** (any
Vs. machine). A cabinet's save state is the core's `RVSD` container; netplay,
movies and Lua are refused on a cabinet. **From v3.2.0 FDS disk writes persist**
(as on Android): a dirty disk is written atomically to
`Application Support/RustyNES/fds-saves/<identity>.fds.sav` on the battery-flush
paths, and the next load boots it through `bootSavedDisk`, which keeps the
pristine disk's identity. A saved file that does not load is copied beside itself
before the game may write over it, as on Android, and with no copy it is not
written (v3.8.2, `FdsDiskSaver.setAside`; this Swift is checked by a source audit
and has not been compiled here). Settings > Controls also gains **Cancel opposite
directions** (default on). **The v3.2.0 Swift compiles** (the iOS workflow's
Simulator build, run 38644695741 on `d53644fd`, which includes the FDS
persistence; no iOS or bridge source changed after it; the v2.9.7 Swift's
run was 37242884341 on `c0b04195`) **and none of it has run on a device**;
the Rust bridge and the Android half are tested. The device checks are
rows T5-T7, T10 and T12 of `docs/mobile-v2.9.3-run-sheet.md`.

**Durable writes and the FDS disk check (v3.6.0, `T-IOS-DURABLE-WRITE`,
`T-IOS-FDS-PERIODIC`).** Every file the app writes goes through
`DurableWrite.write(_:to:)` (`DurableWrite.swift`), the Swift counterpart of the
desktop's `atomic_write.rs`: an exclusively created sibling scratch file named
with the pid and a counter, every byte written, `fcntl(F_FULLFSYNC)` (falling
back to `fsync`), `rename(2)` over the target, and an `fsync` of the directory;
on a failure the scratch file is removed and the error propagates. Foundation's
`.atomic` option, used until then, renames a scratch file into place but syncs
neither it nor the directory, so a power loss could leave an empty or
truncated save under the new name. FDS saves, battery saves, per-game
overrides, movies, HD packs and palettes (the ticket's list) and every other
writer (save states, the library index, the RA sidecar, the key migration,
crash reports) use it. An FDS disk is now also checked **once a second** while
a game runs (`AppModel.startFdsPoll`, `FdsDiskSaver`, writing off the main
actor and retrying a failed write), as Android has since #605's review; until
v3.6.0 iOS wrote it only on backgrounding, a game switch and close.
`crates/rustynes-test-harness/tests/ios_source_audit.rs` pins the wiring (no
other Swift file writes with `Data.write(to:)`, the sequence's order, the
ticket's sites, the timer's life). **Not compiled on the machine that wrote it**
(Linux); the device rows are T13-T14 of `docs/mobile-v2.9.3-run-sheet.md`.

**The game database's load-time corrections (v2.9.8).** The shared bridge now
corrects a cartridge before the core parses it (`rustynes_gamedb::correct_rom`:
mapper, submapper and region fixes, the NES 2.0 guard, the PAL / Dendy
promotion of an iNES 1.0 image) and corrects the built console
(`rustynes_gamedb::correct_console`: the hardwired-mirroring override, on both
consoles of a cabinet), through the same two functions as the desktop, the
browser and the libretro core (`docs/frontend.md`, "One correction path for
every platform"). Until v2.9.8 iOS, like Android, ran every image with its dump's
header. The change is in the Rust bridge only (`build_console`), so no Swift
changes; only the vendored table is read.

**Still NOT on the iOS bridge.** The debugger's **`.dbg` ca65/cc65 source
maps**. (The desktop's **20-band EQ**, listed here until v3.8.0, reached the
bridge in v3.7.0; see "The mobile extras" above. The audio-depth panel's 5-band
EQ runs after it in the sink.)

**Maintainer-manual carryovers** (cannot be CI-self-certified, mirroring the
Android line): an Apple Developer Program account + bundle ID; the signing secrets
(`fastlane match` private repo + the App Store Connect API key); app-icon /
launch-screen art; and the **on-device TestFlight verification** (ROM import,
save-states / rewind, MFi controller, audio + interruptions across iOS 16/17/18,
no crashes on 5-10 test ROMs, ProMotion pacing, an accurate privacy label). See
`ios/README.md` for the local-build + verification checklist.
