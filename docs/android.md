# RustyNES on Android

> **Current distribution (checked 2026-12-20, v3.8.0).** The store-launch
> targets below (v2.1.0, later v2.2.0 and v2.3.0) were retired and **no store
> launch has happened**. Android is a **build-it-yourself sideload**: no
> prebuilt release APK is distributed, and **no APK is attached to GitHub
> Releases**, so build one from `android/` as described below. CI uploads only debug-signed AABs (it has no upload key, so the
> release build falls back to the debug signing config), as workflow
> artifacts. A free store
> listing (Google Play, F-Droid) waits until after the v3.x hardware-verification
> release, which includes the first device run
> ([line plan](../to-dos/archive/plans/v2.x/v2.9.4-to-v3.0.0-line-plan.md), ADR 0043). The
> paragraph that follows is the 2026-06-23 plan, kept as history.
>
> **What the app has at v3.8.0.** Everything the v1.8.0 paragraph below lists
> as shipped or next has landed: the wgpu `SurfaceView` renderer and its
> shaders (v1.8.4, an opt-in "GPU renderer" switch in Settings; the `Bitmap`
> blit stays the default), Lua scripting, RetroAchievements and direct-IP / LAN
> netplay (v1.8.6), room-code netplay (v1.8.7), FDS, NSF and the Vs.
> `DualSystem` cabinet (v2.9.7), and the mobile extras (v3.7.0, below). The
> About page names 265 mapper families and AccuracyCoin 147/147; until v3.8.0
> it said 172 or "101+" and 141/141. The v3.8.0 core changes reach the app with
> no app change: the VRC7's FM sound, and four-screen cartridges whose header
> says so. Not on the app: the desktop's two v3.8.0 emulation switches (the late
> 2A03's repeated sample fetch, the MMC5A); the app runs the stock behaviour. A
> hand-set `FourScreen` came to the app in v3.8.2 (below). Ghost racing is desktop-only.
>
> **History, the release replan (maintainer, 2026-06-23; retired, see the first paragraph): the Google Play *production* launch is
> deferred to v2.1.0.** The v1.8.x line keeps shipping as **GitHub-sideload** builds,
> but the Play production launch is held until after **v2.0.0 "Timebase"** — the
> Android app is finalized across **v2.0.1–v2.0.4** on the v2.0.0 core and launched
> **jointly with iOS at v2.1.0**. RustyNES is permanently open-source and income-free
> (ADR 0035): the Play-Store launch material in this doc describes a free-app launch,
> not a near-term step. See
> [`to-dos/archive/plans/v2.x/v2.0.x-mobile-finalization-plan.md`](../to-dos/archive/plans/v2.x/v2.0.x-mobile-finalization-plan.md).
>
> **History, the status at v1.8.0 "Android": a working emulator, verified on hardware.** The
> shared `rustynes-mobile` bridge, the `rustynes-android` platform crate, the
> Gradle/Compose app, and the Android CI gate are in place, and the app has been
> run end-to-end on a **Samsung Galaxy Z Fold 7** (Android 16, arm64): nestest
> passes all 14 CPU suites (the core is cycle-accurate on ARM), audio plays
> through `AudioTrack`, touch + hardware-gamepad input drive P1, save-states /
> SRAM / a recent-ROMs library persist, and the app runs full-screen on both the
> cover and the unfolded inner display with the system bars auto-hidden.
> **Shipped then:** core + video (RGBA `Bitmap` blit) + audio + touch/gamepad +
> save-states/auto-resume + pause/fast-forward/mute + SAF ROM library. The wgpu
> `SurfaceView` renderer with the NTSC/CRT shaders came in v1.8.4
> (`NativeRenderer.kt`); where it does not start, the app goes back to the `Bitmap`
> (v3.8.3). See the release train in
> [`to-dos/archive/plans/v1.x/v1.8.0-android-plan.md`](../to-dos/archive/plans/v1.x/v1.8.0-android-plan.md).
> Per the locked MVP, netplay / RetroAchievements / Lua remain deferred to a
> follow-up mobile point release. *(Since landed: RetroAchievements and Lua in
> v1.8.6, room-code netplay in v1.8.7; see below.)*

## Architecture

![Blueprint drawing RNE-MOB-001, "RustyNES v3.8.0 - one core, two phone apps", in five layers. Layer 1: the android/ Jetpack Compose app (Kotlin; Material 3 UI, touch overlay, hardware gamepads; audio through Kotlin AudioTrack; minSdk 26, targetSdk 37) and the ios/ SwiftUI app (Swift; touch controls, GameController; AVAudioSession on the Swift side; deployment target iOS 17.0). Layer 2: each app reaches the Rust through UniFFI-generated Kotlin or Swift (NesController), and through JNI or the C ABI header rustynes_ios.h. Layer 3: rustynes-android (wgpu on a SurfaceView, the opt-in GPU renderer, built as librustynes_android.so) and rustynes-ios (wgpu to Metal, a CoreAudio sink through cpal, built as librustynes_ios.a), both using rustynes-gfx-shaders. Layer 4: rustynes-mobile, the shared bridge (class NesController with load_rom, run_frame, drain_audio, set_buttons, save_state, load_state and rom_identity; ROM buffers capped at 16 MiB; profile release-mobile with panic = unwind), which drives rustynes-gamedb, rustynes-netplay, rustynes-script, rustynes-ra (with rustynes-cheevos) and rustynes-hdpack. Layer 5: rustynes-core, no_std plus alloc and deterministic, using the cpu, ppu, apu and mappers crates. Facts: 265 mapper families, AccuracyCoin 147/147, emulation epoch 14, .rns save states load on desktop, Android and iOS; not on the phones at v3.8.0: ghost racing, the two v3.8.0 emulation switches, a hand-set FourScreen](images/android/shared-core.svg)

*Drawn by agy from a fact sheet checked against the code
(`images/android/src/`); the crate graph below has every dependency edge.*

RustyNES ports to Android the same way it ports to the browser: the pure-Rust,
byte-identical core is unchanged, and only a new *host* is written. Nothing here
touches the chip stack or the emitted-frame/sample contract, so **AccuracyCoin
147/147** (v3.8.0, `docs/STATUS.md`) and the oracles stay green on host CI; the Android CI only proves
the build links and runs the JVM unit tests.

<!-- Diagram source: images/android/app-layers.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/android/app-layers-dark.svg"><img src="images/android/app-layers-light.svg" alt="The Android app&#x27;s layers: inside android/ (the Gradle module), the Jetpack Compose shell in Kotlin (SAF ROM picker, touch overlay, settings, save-state manager) drives the emulator through the UniFFI-generated NesController, reaching rustynes-mobile (the shared, typed control surface: load_rom, run_frame, set_button, save_state, #[uniffi::export]) through generated Kotlin bindings, and rustynes-android (the hot glue UniFFI cannot do: ANativeWindow to wgpu, audio through Kotlin&#x27;s AudioTrack, android_main for the spike) through JNI; rustynes-android depends on rustynes-mobile, which drives rustynes-core with the cpu, ppu, apu and mapper crates, the byte-identical cycle-accurate core, never touched"></picture>

The same picture from the crate graph, with the iOS app beside it (an arrow
points to what a part uses; the crate edges are `cargo metadata`'s normal
dependencies at v3.8.0, `rustynes-gfx-shaders` only on its target OS; the
dotted edge is the bridge compiling two desktop source files through
`#[path]`, not a dependency):

<picture><source media="(prefers-color-scheme: dark)" srcset="images/android/mobile-bridge-dark.svg"><img src="images/android/mobile-bridge-light.svg" alt="Crate graph of the mobile apps at v3.8.0. The Jetpack Compose app uses rustynes-mobile through UniFFI-generated Kotlin and rustynes-android through JNI; the SwiftUI app uses rustynes-mobile through UniFFI-generated Swift and rustynes-ios through the rustynes_ios.h C header. rustynes-android and rustynes-ios both depend on rustynes-mobile and rustynes-gfx-shaders. rustynes-mobile depends on rustynes-core, rustynes-gamedb, rustynes-netplay, rustynes-script, rustynes-ra and rustynes-hdpack; gamedb, netplay and script depend on rustynes-core; rustynes-ra depends on rustynes-cheevos; rustynes-hdpack and rustynes-core depend on rustynes-ppu. A dotted edge shows rustynes-mobile compiling eq.rs and genie_db.rs from rustynes-frontend"></picture>

- **`crates/rustynes-mobile`** — the platform-agnostic bridge. Owns the typed
  control surface over `rustynes_core::Nes` and lets UniFFI generate the Kotlin
  (Android) and Swift (iOS, v1.9.0) bindings from the `#[uniffi::export]`
  surface. `std`, host-testable, no new determinism surface. Shared verbatim with
  the iOS host (`docs/ios.md`).
- **`crates/rustynes-android`** — the Android platform crate. Carries only the
  narrow JNI/surface/audio glue UniFFI can't express, all behind
  `#[cfg(target_os = "android")]`. Holds the `android_main` entry for the beta.1
  winit+wgpu+egui spike. This is the one mobile crate that carries `unsafe`.
- **`android/`** — the Gradle module: a Material-3 Jetpack Compose shell that
  drives the core through the generated `NesController`. `cargo-ndk` produces the
  per-ABI `.so`; UniFFI generates the Kotlin bindings; both are wired as Gradle
  build steps.

See [ADR 0024](adr/0024-mobile-bridge-and-hybrid-android-host.md) for the binding
and rendering decisions (UniFFI bridge plus the hybrid wgpu/Compose host).

## Determinism & data

- Input converges on the **single late-latched `Buttons` mask per port**, exactly
  as the desktop and wasm hosts do — touch and hardware gamepad are
  indistinguishable to the core, so TAS/netplay/rollback are unaffected.
- **Input never waits for the emulator (v2.7.4, audit MOB-01).** `set_buttons` /
  `set_button` write per-port atomics outside the controller's lock, and each
  frame latches them into the core just before it runs — the point at which a
  lock-waiting call used to land, so emulated input timing is unchanged. Before
  v2.7.4 a touch event on the UI thread waited out a whole frame (or a netplay
  rollback, a Lua callback) for the same mutex `run_frame` holds. This is shared
  with iOS: it lives in `rustynes-mobile`.
- **ROM buffers are capped at 16 MiB at the bridge (v2.7.4, audit MOB-02)**,
  compressed or not. Only zip entries were bounded before; a plain file of any
  size reached the core, which copies it whole and then again into PRG and CHR.
- **ROM images get the game database's load-time corrections (v2.9.8).** The
  bridge's `build_console` runs `rustynes_gamedb::correct_rom` on a cartridge
  before the core parses it (mapper, submapper and region fixes, the NES 2.0
  guard, the PAL / Dendy promotion of an iNES 1.0 image) and
  `rustynes_gamedb::correct_console` on the built console (the hardwired
  mirroring override; both consoles of a Vs. cabinet). These are the functions
  the desktop, the browser and the libretro core call (`docs/frontend.md`, "One
  correction path for every platform"). Until v2.9.8 the bridge applied none of
  them, so a ROM such as *Seicross* that needs its database row hung on a
  phone. Only the vendored table is read. Shared with iOS: it lives in
  `rustynes-mobile`.
- **Movies and netplay own the timeline (v2.9.9, NF-18).** Both carry controller
  input only, so the bridge refuses whatever would change the machine outside
  that stream: while a movie records or plays, or a netplay session runs (or has
  ended in an error not yet left), `reset` and `power_cycle` are no-ops and
  `load_state` returns `SaveState`; a movie cannot start during netplay
  (`movie_record_*` no-op, `movie_play` returns `Movie`) and netplay cannot start
  during a movie (`np_*` return `Netplay`). Existing error variants, so the
  generated bindings are unchanged; the hosts should grey the controls to match.
  The desktop's rule (`docs/frontend.md`, "Session lockout"). Shared with iOS.
- **A session never reaches the player's save (v2.9.0; disks from v3.8.2).** While
  a movie or netplay session has the console, and after it, `battery_ram` reports
  the save RAM from before it, and since v3.8.2 `disk_image_bytes`,
  `disk_is_dirty` and `clear_disk_dirty` answer for the disk from before it too;
  until then a movie played on a disk game had its disk stored over the
  player's. The game gets its own save back, and saving goes on, at the next load
  or (v3.8.2) at a `power_cycle` once the session has ended. Shared with iOS.
  **v3.5.0:** an FDS disk swap (`set_disk_side`) and a Vs. coin (`insert_coin`)
  are refused too, during a netplay session (`Netplay`) and during playback
  (`Movie`), and allowed during a recording, which records them (`.rnm` format
  7). Until v3.5.0 the bridge asked nothing before either, so a coin or a swap
  happened on one peer only and the session desynced. Both now return a
  `Result`, so the generated Kotlin `setDiskSide` / `insertCoin` throw
  `MobileException` and the Swift ones `throws`; the Android media buttons show
  the reason in a toast, the iOS ones in the warning alert.
- **Per-game stores are keyed by the core's ROM identity (v2.9.9, NF-21).**
  `NesController.romIdentity()` returns `Nes::rom_sha256` as lowercase hex: the
  bytes after the 16-byte iNES header, of the UNPACKED image (the whole image for
  FDS, NSF and UNIF), the key the desktop gives slots, `.sav` and cheats.
  `romIdentityOfFile(bytes)` computes the same without building a console (a
  library import needs no FDS BIOS). Until v2.9.9 the app keyed everything by
  `sha256Hex` of the file as read, header and `.zip` container included, so two
  dumps differing only in their header did not share saves and a re-zipped ROM
  lost them. `prepareRom` and the folder import now run
  `RomKeyMigration.migrate(filesDir, legacy, identity)` (`Persistence.kt`) before
  touching any store. It moves, once, `battery/<k>.sav`, every file in
  `states/<k>/` (auto-resume, slots, thumbnails), `ra-progress/<k>.rap`,
  `boxart/<k>.png`, the `game_config.json` entry and the `library.json` entry. A
  store moves only into an EMPTY new key; a file is written atomically under the
  new key, read back and compared before the old copy is deleted; a key already
  taken is never overwritten (the old copy then stays as an orphan). A store
  counts as moved only once the old copy is deleted; when the delete fails, the
  next open (every open runs the migration, the old key recomputed from the
  file) finds the identical copy under the new key and finishes the move. Equal keys
  (an FDS disk, an NSF or a UNIF board opened unzipped) do nothing.
  `RomKeyMigrationTest` pins the rules on the JVM. **Not migrated:** Play Games
  cloud snapshots (`rns.<k>.auto`, remote); the next push writes the state
  under the new key. The RA progress sidecar is now read from the same key it is
  written to (`emulator.romSha`), where it used to read the whole-file hash.
  Device rows: M1-M4 of `docs/mobile-v2.9.3-run-sheet.md`.
- Save-states use the **platform-independent `.rns` format**, so a state saved on
  desktop loads on Android and a `.rnm` TAS replays bit-identically — desktop⇄
  Android cross-play stays valid.
- **No commercial ROMs are ever bundled.** ROM bytes come exclusively from the
  Storage Access Framework document picker (no path, raw bytes → `Nes::from_rom`).
  The **`foss`** build declares no storage permission and collects nothing; its
  network permissions are `INTERNET` and, from v3.6.0, `ACCESS_LOCAL_NETWORK`
  (asked for only when LAN netplay starts; see "Android 17" below);
  the **`play`** build adds only the optional free Google Play services (Play Games,
  Cast, Play Integrity, in-app update, cloud save), which use the network and
  Google-account data — with no ads, no tracking, and no billing.

## The automatic state in the cloud

`CloudSync.kt` (v3.8.3; the `play` build, when cloud saves are on). The cloud has one copy
of the automatic state per game. Three rules hold whatever happens in between:

- **A copy of another device never gets into the game by itself.** The cloud is asked when a
  game is opened, and by the time its answer comes the game runs. So another device's copy
  is always a question to the player. That asks once more than it would have to where only
  one side has gone on, and it can lose nothing.
- **Nothing in the cloud is replaced that this device has not sent, taken or been told to
  replace.** The hashes of those copies are remembered (`CloudFiles.ours`, the last 16), and
  they are compared in the same open in which the new one is written.
- **What this device sends is its own from before it leaves.** The hash is on the drive
  first. A push whose outcome comes late, or never, is known again when it is met in the
  cloud, also by the next opening of the game.

| state | meaning | is this device's state sent |
| --- | --- | --- |
| `FREE` | nothing is open between the two | yes |
| `ASKING` | the game was opened and the cloud asked for its copy | no |
| `HELD` | the cloud has a copy that is not this device's | no |

Every event in every state (`-`: nothing changes, as for one that comes too late).
`CloudSyncTest` reads this table.

| event | `FREE` | `ASKING` | `HELD` |
| --- | --- | --- | --- |
| `ASK`: a game was opened | `ASKING` | - | - |
| `NOTHING_NEW`: no copy, no answer, or a copy of this device's own | - | `FREE` | - |
| `ANOTHER`: a copy that is not, two copies, or one that cannot be read, met in the answer or by a push | `HELD` | `HELD` | - |
| `SETTLED`: the player keeps this device's, or the cloud's is in this device's files | - | - | `FREE` |

If the player takes the cloud's copy, the game stands still while it is loaded and written to
this device's files: the save, the disk, then the state. Only then is it settled. A process
that ends between any two of these finds one side's save and asks again; so does a write that
failed. So does a session that does not save because the file could not be read, and a Datach
game whose shared memory was not stored (v3.8.4). A question that is not answered comes again
when the game is opened the next time,
and so does one that a push raised while the app was leaving the screen.

The files belong to one opening of the game (`GameSession`), and so does every answer. An
opening that has ended sends, takes and writes down nothing more. A second state to send waits
for the first.

**Two copies of one slot.** Two devices that both wrote while they were offline leave two
copies in Play Games. The app opens with the policy "manual" (until v3.8.3 "most recently
modified", with which Play Games threw one away by its time stamp before the app saw it), gets
both, and `settle` in `CloudConflict.kt` says what is done. Time stamps have no say. A copy is
`past` if this device has sent it, taken it or given it up: then it holds that copy or a later
state itself, and nothing is lost with it. `CloudConflictTest` reads this table; the columns
are this device's copy, as Play Games holds it.

| the cloud's copy | cannot be read | empty | past | unknown |
| --- | --- | --- | --- | --- |
| cannot be read | `LEAVE` | `LEAVE` | `LEAVE` | `LEAVE` |
| empty | `LEAVE` | `SERVER` | `MINE` | `MINE` |
| past | `LEAVE` | `SERVER` | `SERVER` | `MINE` |
| unknown | `LEAVE` | `SERVER` | `SERVER` | `ASK` |

`SERVER` and `MINE` keep that one, and the same bytes on both sides are one copy. What is
kept then goes through the events above, so another device's copy is still a question. `ASK`
is the same question with the two copies in it; closing the dialog leaves both in place. `LEAVE`
changes nothing, and no state is sent (`ANOTHER`). Play Games may answer a settled pair with
another pair: that is settled again, up to four times, and then left. After the player has chosen,
another pair is a new question instead, unless both copies are the same or one is empty, and the
choice counts as carried out only when the copy that is kept has the chosen bytes. The automatic push
settles nothing: it leaves the two as they are, and the next opening of the game sees to them.

The numbered slots stay on the device. Copies of them that an earlier private build may have
put into a cloud are not used any more, and RustyNES does not delete them.

None of it has run against the Play Games service. Run-sheet rows R9 and R10 of
`docs/mobile-v2.9.3-run-sheet.md` are to do that.

## Prerequisites

```bash
# Rust targets (arm64 ships; x86_64 is the emulator/CI ABI)
rustup target add aarch64-linux-android x86_64-linux-android
# cargo-ndk drives the NDK cross-compile
cargo install cargo-ndk --version "^3"
# Android SDK + NDK r27+ (16 KB-aligned .so, required for Android 15+ on Play).
# Point cargo-ndk at the NDK:
export ANDROID_NDK_HOME=$ANDROID_HOME/ndk/<version>     # e.g. 29.0.14206865
```

## Build

### Just the Rust libraries (what host/CI verifies)

```bash
# Cross-compile both crates for the shipped ABIs. `release-mobile` is the
# workspace `release` profile with `panic = "unwind"` (v2.7.4, audit MOB-03):
# `release` aborts on panic, which made every panic guard on the mobile FFI
# dead code. It costs about 18% native size on arm64 and no measurable frame
# time (v2.7.4, `cargo ndk`, the same tree built both ways):
#   librustynes_android.so 11.64 MB -> 13.74 MB, librustynes_mobile.so
#   6.21 MB -> 7.32 MB; `nes_run_frame_nestest_fast` 3.947 / 3.936 ms (abort)
#   vs 3.949 / 3.940 ms (unwind), interleaved on one host.
cargo ndk -t arm64-v8a -t x86_64 --platform 26 \
  build --profile release-mobile -p rustynes-mobile -p rustynes-android

# Generate the Kotlin bindings from the built arm64 cdylib (API is
# target-independent, so any built library is a valid source of truth):
cargo run -p rustynes-mobile --bin uniffi-bindgen -- \
  generate --library target/aarch64-linux-android/release-mobile/librustynes_mobile.so \
  --language kotlin --out-dir target/uniffi-kotlin
```

The control surface is also exercised on host: `cargo test -p rustynes-mobile`
boots a synthetic NROM image, runs frames, round-trips a save-state, and checks
the input-mask + port-validation logic — all without any commercial ROM.

### The full app (Gradle)

The Gradle module wires `cargo ndk` (→ `app/src/main/jniLibs/<abi>/`) and
`uniffi-bindgen` (→ generated Kotlin) as `preBuild` dependencies, so a normal
Gradle invocation rebuilds the native libraries and bindings as needed:

```bash
cd android                               # ./gradlew is committed (version: gradle/wrapper/gradle-wrapper.properties)
./gradlew :app:installDebug              # alias -> installFossDebug (the default foss flavor)
./gradlew :app:assembleFossDebug         # foss (F-Droid/sideload) debug APK — no Google SDKs
./gradlew :app:assemblePlayDebug         # play (Google Play) debug APK
./gradlew :app:assembleFossRelease       # foss release APK, the sideload build (debug-signed unless signing credentials are supplied)
./gradlew :app:bundleFossRelease         # foss release AAB (debug-signed unless signing credentials are supplied)
./gradlew :app:bundlePlayRelease         # play release AAB (debug-signed unless signing credentials are supplied)
```

**Prebuilt Rust (`-PrustynesPrebuiltLibs=<dir>`, v3.7.1).** With this property
set, `preBuild` depends on `usePrebuiltRust` instead of `uniffiBindgen` (and so
`cargoNdkBuild`): no cargo runs, and the libraries and bindings are copied from
`<dir>` into the same two places the cargo tasks write. The layout is what CI's
`cross-build` job uploads:

```text
<dir>/jniLibs/<abi>/librustynes_mobile.so       # every ABI the build packages
<dir>/jniLibs/<abi>/librustynes_android.so      # (rustAbis: arm64-v8a + x86_64 by default)
<dir>/kotlin/uniffi/rustynes_mobile/rustynes_mobile.kt
```

A relative path resolves against the workspace root. The build fails at
configuration time if the directory is missing or empty, or lacks any of those
files for an ABI it packages (`-PrustynesAbis=armeabi-v7a` adds that ABI to the
check), so it cannot produce an APK without native libraries. Locally there is
no reason to set it; unset, the build is unchanged. CI uses it so the Rust is
compiled once per run instead of three times (see CI below).

> **v2.0.1 (ADR 0025): the `distribution` flavor dimension.** The build now splits into a
> **`foss`** flavor (default) and a **`play`** flavor, so AGP names the variant tasks
> per-flavor (`assembleFossDebug`, `bundlePlayRelease`, …). The bare `installDebug` is kept as
> an alias to `installFossDebug` so the existing dev/CI command is undisturbed; the aggregate
> `assembleDebug` / `bundleRelease` anchors still fan out to both flavors. See "No
> monetization (ADR 0035)" below.

`minSdk 26` (AAudio floor), `targetSdk 37` (Android 17, from v3.6.0; this line
read 35 for several releases after the build moved to 36), and compileSdk
**37.1** from v3.7.2 (37 before). Compose 1.13.1 (BOM 2026.12.00) and Coil 3.7.0
declare in their AAR metadata that a consumer must compile against API 37.1, and
`checkAarMetadata` fails the build against 37.0. A minor API level has no plain
integer form, so `app/build.gradle.kts` uses the block form:

```kotlin
compileSdk {
    version = release(37) {
        minorApiLevel = 1
    }
}
```

That changes only the compile-time API surface: targetSdk stays 37 and minSdk 26,
so no runtime behaviour moves. UniFFI 0.33's generated Kotlin would otherwise call
`reachabilityFence` (Android 9, API 28); `crates/rustynes-mobile/uniffi.toml` sets
its Java 8 mode, and CI fails the Android build if the generated bindings call it, which keeps the app
running from Android 8. Ship ABI is `arm64-v8a`; `x86_64` is included for the emulator. The release build runs
R8 (`proguard-rules.pro` keeps the JNA + generated-binding classes).

## Signing & distribution

Release signing reads a **gitignored** `android/keystore.properties`
(`storeFile`, `storePassword`, `keyAlias`, `keyPassword`) — this is the Play App
Signing **upload key** only; Play manages the app signing key. A sideload
(`foss`) build never passes through Play App Signing, so for it the same key
is the app's signing key, and users' upgrades depend on it staying the same. The same
credentials can come from the environment instead: `RUSTYNES_UPLOAD_STORE_FILE`,
`RUSTYNES_UPLOAD_STORE_PASSWORD`, `RUSTYNES_UPLOAD_KEY_ALIAS` and
`RUSTYNES_UPLOAD_KEY_PASSWORD`. `keystore.properties` wins when both exist;
the variables are read only when `RUSTYNES_UPLOAD_STORE_FILE` is set. When
neither is present, the release build falls back to the **debug** signing config
(`android/app/build.gradle.kts`). A local `assembleFossRelease` then produces
a debug-signed APK that installs on a device; CI's bundle job produces
debug-signed AABs, which a device cannot install directly (an AAB needs
`bundletool` or Play delivery) and Play would reject. The debug keystore is the
builder's own (`~/.android/debug.keystore`), so a build from another machine
will not install over it as an upgrade; do not redistribute debug-signed builds.

Emulators are allowed on Google Play (RetroArch / Dolphin / PPSSPP ship there)
**given no bundled ROMs and no ROM downloader** — RustyNES is compliant by design.
A guaranteed sideload / F-Droid + GitHub-Releases channel is maintained so the
project never depends solely on Play (also the home for the optional egui-debugger
power-user build).

## No monetization (ADR 0035)

RustyNES is permanently open-source and income-free — see
[ADR 0035](adr/0035-rustynes-is-permanently-non-commercial.md). The Android app is a
**free download** with every feature unconditionally available: no ads, no tracking,
no demo/time gate, no in-app purchase, and no paid unlock. There is no `LicenseManager`
paywall, no `full_unlock` product, and no freemium ad layer — the app that was
previously planned as an ad-supported / one-time-unlock freemium model (an earlier
`docs/monetization/` design set and the `rustynes-monetization` crate) was never
shipped to a store, and that plan and crate have since been removed entirely.

**`foss` / `play` flavor split (ADR 0025, amended by ADR 0035).** The build still
splits into a **`foss`** flavor (default — no Google SDKs; the **F-Droid** +
GitHub-sideload artifact) and a **`play`** flavor (optional free Google Play
services — Play Games achievements, Cast, Play Integrity, in-app update, cloud
save). Both flavors are free with identical gameplay features; the `play` flavor
carries no billing or ad SDKs. See
[`../to-dos/archive/plans/v2.x/v2.0.x-mobile-finalization-plan.md`](../to-dos/archive/plans/v2.x/v2.0.x-mobile-finalization-plan.md)
for the historical planning record.

## F-Droid anti-features (v3.4.0 decision)

F-Droid labels an app with an anti-feature when it relies on something F-Droid
users may want to avoid. Two of them concern network services, defined on
[f-droid.org/docs/Anti-Features](https://f-droid.org/docs/Anti-Features/) and,
for the 2024 split between them,
[This Week in F-Droid, 2024-07-25](https://f-droid.org/2024/07/25/twif.html)
(both read 2026-10-16):

- **`NonFreeNet`**: "applied to apps that promote or depend entirely on a
  proprietary network service".
- **`TetheredNet`**: apps relying on services that cannot be changed. The two
  are "totally orthogonal"; a non-free but self-hostable server is
  `NonFreeNet` only.

What the `foss` build (the F-Droid artifact) can contact, each only on the
user's action:

| Service | Free server software? | Changeable by the user? | Verdict |
| --- | --- | --- | --- |
| Netplay lobby + TURN | Yes: the lobby is our GPL code (`examples/signaling_server.rs`, `services/hosted/`), the relay is any standard TURN server (the `deploy/` bundle ships coturn) | Yes: signaling URL, STUN list and TURN trio are Settings fields, and F-Droid builds without `RUSTYNES_HOSTED_BASE`, so the build has no built-in service at all | Neither |
| RetroAchievements | The site's code (RAWeb) is GPL-3.0, but RetroAchievements' [terms](https://retroachievements.org/terms) keep the achievement definitions (trigger logic) proprietary, and those definitions are what the app fetches and runs | No: the app talks to retroachievements.org and exposes no host setting | `NonFreeNet` and `TetheredNet` |
| Box art (libretro-thumbnails on GitHub; TheGamesDB with the user's own key) | Community image collection / third-party database | No | Not declared: a convenience lookup, neither promoted nor depended on; recorded so F-Droid's reviewers can decide |

**Decision:** declare **`NonFreeNet`** and **`TetheredNet`** on the F-Droid
build, both for the optional RetroAchievements integration. RustyNES does not
"depend entirely" on RetroAchievements (it is off until the user logs in, and
every feature works without it), but the app does promote it (a login screen
and achievement UI), and its content is proprietary; when the definition can be
read either way, the label is the honest default for users who avoid such
services. Netplay needs neither label: everything it uses is free software and
user-replaceable, and the F-Droid build contains no hosted endpoint.

**Where it is declared:** F-Droid's own metadata for the app (the
`AntiFeatures:` field of its file in the `fdroiddata` repository), written when
the app is submitted; this repository has no F-Droid metadata file to carry it.
The submission is the store-listing step deferred by ADR 0035. F-Droid's
reviewers make the final call; this records what RustyNES will ask for and why.

## The mobile extras (v3.7.0)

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
- **Settings:** "Per-game picture corrections" (on by default, with a hint
  when the open game is listed), "Equalizer (20-band)" (sliders labelled from
  `equalizerBandFrequencies()`, a Flat button), and "Game Genie codes", which
  opens `CheatsSheet` (Cheats.kt): the database's codes for the game, grouped by
  category, and a typed code. The ticked codes are saved per game (`CheatStore`,
  SharedPreferences `cheats`, keyed by ROM identity) and re-applied when the game
  is opened. The EQ gains and the switch are pushed to every new controller
  (`applyAudioVideoPrefs`), since each opened ROM builds one.
- **`T-RA-HARDCORE-RESUME` (maintainer, 2026-11-08: keep the refusal).** The
  RetroAchievements session is created after `prepareRom` builds the controller,
  so the bridge alone let the auto-resume load through and then power-cycled
  when hardcore took effect: the game restarted with nothing saying why.
  `AutoResume.decide` now refuses the load first when hardcore is on and there is
  a saved login (until v3.8.2, when RA was on), keeps the state (it resumes once hardcore is off), and the status line
  says "started from power-on: RetroAchievements hardcore does not allow
  resuming a saved state". JVM test: `MobileExtrasTest`. iOS has no auto-resume
  path, so nothing changes there. **The state stays as it is for as long as that opening
  of the game lasts (v3.8.4)**: the first pause wrote the new session over it. The game's
  own save is written as always, and a state that is then older than it is not resumed.
- **Off is off (v3.8.4).** Switching RetroAchievements off logs the running game out, after
  its progress is written, so hardcore ends with it; the saved login stays and is used when
  it is switched on again. While a game is paused the app still lets the server's answers
  in, and shows what the bridge has to say.
- **A game that cannot be saved is not closed over the player's head (v3.8.4, `Leaving.kt`).**
  Before the player ends a game everything the app keeps of it is written and waited for: the
  battery save, the disk, the memory shared by the Datach's games and the achievements'
  progress. If one of these fails the game stays, and a dialog says what failed and why, with
  "Close and lose the progress" and "Keep playing". Every way out goes through it: Close, any
  other game (library, recents, file picker), back where the system
  ends the activity with it, another language, and the restart for an update. A match, by
  address or by room code, ends no game: it runs on the same console, and the bridge keeps the
  player's save for afterwards. There is one question at a time, with what was asked for last,
  and it is kept with the game, so a turned screen shows it again. The automatic state is the
  place in the game and no progress in it, so it is told of as before and not asked about.
  Nor is anybody asked about what has been told and cannot be made good: a session that does
  not save because its file could not be read, and a disk write that the game left half done.
  **When the system ends the app nobody can be asked:** the app swiped away, the small
  picture-in-picture window closed, memory taken back, a change of the system's language. What can be written is written as the app leaves the
  screen, and what fails then is told while the app is still there to do so.
- **Power Cycle (v3.8.4)** stands beside Reset: it brings the player's save back after a
  movie or a match and starts hardcore that waited, as the messages ask for. Pause does not
  stop a match, as on the desktop.
- **Pads and ports (v3.8.4).** The four-player adapter is plugged in while a pad is on P3 or
  P4, whatever their number: of two pads one can be put there. A pad that went away while the
  app was in the background gives its port back.
- **What the automatic state is worth (v3.8.3, `crates/rustynes-mobile/src/resume.rs`,
  `AutoStates.kt`).** It is taken only while the game is the player's own: a movie's and a
  netplay session's memory is not, and until v3.8.3 it was kept and could be put back over
  the save. It is resumed only if it holds the very save that is on file. If the game has
  saved since, it starts from that save and says so: content decides, not a clock. Every
  place that ends a game (pause, close, another game, the app's end) keeps it by the one
  function.
- **A state from the cloud (v3.8.3, `CloudSync.kt`).** Another device's copy is
  always a question to the player, and until it is answered this device sends none. States and
  events: "The automatic state in the cloud" above.
- **One game in another's place (v3.8.3, `GameGate.kt`, `Turns.kt`).** The running game
  stands still from the moment its save, disk and state are written until the next one is in
  its place. The two can be the same game, and a frame in between made progress that one of
  the two sessions then lost. A write that comes later still (one that had failed) does not
  replace what the later session has written.
- **The saved login (v3.8.3).** Every new game's controller logs in with it
  (`startSavedLogin`); it did only once the achievements sheet had been opened.
- **Pace (v3.8.3).** A frame lasts what the core says for the game's region
  (`frame_period_nanos`), also when the sound does not lead the loop: a PAL or Dendy game
  ran 20 % too fast when muted.
- **`T-ANDROID-GPU-FRAMESKIP`.** With the GPU renderer on, the 61,440-pixel
  RGBA -> ARGB pack is no longer done every frame: `CpuFrame` remembers the
  frame and packs it only when something reads it. A clip recording or an
  external display reads every frame, so they force the pack each frame as
  before; a screenshot packs the remembered frame first
  (`capture.refreshLatest`). `CpuFrameTest` checks that every read sees the
  frame the always-pack loop showed, over random frame sequences. No
  throughput is claimed: that is run-sheet row F1, on a device.
- **MOB-08, the nine Kotlin TODOs** (`to-dos/archive/plans/research/v3.1-line-survey-oracle-backlog.md`):

  | Site | Outcome |
  | --- | --- |
  | `BoxArt.kt` box-art fallback source | FIXED: stale. `ScraperSources.kt` has tried TheGamesDB (the user's key) and ScreenScraper (gated off until RustyNES registers a devid) before libretro since v1.8.8; the comment now says so. `Mob08Test` pins the libretro candidate URLs |
  | `States.kt` live save-state thumbnails | FIXED: Save captures the current frame (`capture.refreshLatest`, then the latest bitmap) and stores a 64 x 60 thumbnail (`Thumbs.downscale`, `Mob08Test`) |
  | `Library.kt` long-press menu | FIXED: a d-pad-only TV opens the tile menu with MENU, the gamepad Y button, or a long press of centre / Enter (`TileKeys.opensMenu`, `Mob08Test`) |
  | `LibraryImport.kt` folder nesting | FIXED: the comment said "one level", but the scan recursed with no bound at all; it now descends at most `ImportWalk.MAX_DEPTH` (8) levels and never re-enters a folder it has seen (`Mob08Test`) |
  | `Capture.kt` audio in clips | RECORDED: an AAC track through a second `MediaCodec` into the `MediaMuxer` needs a device to verify (no JVM reach), so it stays video-only; the TODO names the plan |
  | `MainActivity.kt` list-detail rail | RECORDED: an expanded-window layout change, verifiable only on a foldable or tablet |
  | `play/CloudSave.kt` 3-way merge | RECORDED AS NOT APPLICABLE: a save state is an opaque binary snapshot with no stored common ancestor, so there is nothing to merge; keep-local / keep-cloud is the complete resolution |
  | `SecurePrefs.kt` Tink key rotation | RECORDED: a maintainer decision (it adds a dependency); Keystore AES-GCM is Android's documented primary mechanism and nothing needs rotation today |
  | `strings.xml` / `MainActivity.kt` `TODO(i18n)` | PARTIAL: every string v3.7.0 adds is in `values/` and `values-es/`; the remaining dynamic status-line literals are a separate sweep |

## CI

`.github/workflows/android.yml` runs on changes to the mobile crates / `android/`:
its `cross-build` job installs the Android targets + cargo-ndk, cross-compiles
both crates for arm64 + x86_64, generates the Kotlin bindings, checks **16 KB ELF
alignment** on the shipped arm64 `.so`, and uploads the libraries and bindings
(`rustynes-android-prebuilt`). The JVM unit-test job and the best-effort AAB
bundle download that artifact and pass `-PrustynesPrebuiltLibs` (above), so
neither installs Rust or re-runs cargo-ndk (since v3.7.1; until then each
repeated the whole cross-build through `cargoNdkBuild`). It is **not** a
required check — accuracy is gated only on host CI.

## Workstream status

| Workstream | State |
|---|---|
| **A** Foundation / build (bridge + platform crate + Gradle/Compose + CI) | **Done** — on-device |
| **C** Audio (`AudioTrack` sink; blocking-write pacing until v3.6.0, then non-blocking writes paced by `AudioPacer`) | **Done** — on-device (the v3.6.0 pacing: emulator only, run-sheet L4) |
| **D** Input (touch overlay + hardware gamepad → one late-latched mask) | **Done** — touch on-device |
| **E** Save-states / SRAM / auto-resume / persistable ROM library | **Done** — save/load on-device |
| **F** QoL (pause / fast-forward / mute) + responsive/foldable/immersive UI | **Done** — on-device |
| **G** Play packaging (release AAB, signing config, distribution) | Release AAB verified (R8, arm64-only); signing is maintainer-manual |
| **M** Freemium $2.99 unlock + 10-min demo gating | Removed entirely (ADR 0035) — RustyNES is permanently open-source and income-free; every feature ships unconditionally available |
| **B** wgpu `SurfaceView` + surface-loss lifecycle | **Done** (v1.8.4): the opt-in "GPU renderer" (`NesSurfaceView`, `NativeRenderer`); the `Bitmap` blit stays the default |
| **F** shaders / palettes / per-game DB / TAS UI | **Done** in the v1.8.x train (`VideoFilter`, a custom `.pal` palette, `GameConfig`, `.rnm` movie playback); this table read "next increment" until v3.8.0 |

**FDS, NSF, the Vs. `DualSystem` cabinet and the SOCD switch (v2.9.7 "Tandem").**
The bridge (`rustynes-mobile`) tells a buffer apart by its leading magic, as the
desktop does: a cartridge, an **FDS disk** (`FDS\x1A` or the raw
`\x01*NINTENDO-HVC*` form), an **NSF / NSFe** file, or a **Vs. `DualSystem`
cabinet** (NES 2.0 Vs. type, or the Vs. database's SHA-256 record). The FDS BIOS
(`disksys.rom`, 8 KiB) is supplied by the host, never shipped:
`NesController.newWithFdsBios(rom, bios, rate)` / `setFdsBios(bios)`, with a disk
that has none failing as `MobileException.MissingFdsBios`. The app answers that
exception with a document picker, stores the BIOS once in
`filesDir/fds/disksys.rom` (`FdsBios` in `Persistence.kt`), and retries the disk.
The control bar gains **Disk A/B** (next side), **Track n/m** with **<** (NSF),
**Screen: left/right** (a cabinet shows one of its two screens at a time) and
**Coin** (any Vs. machine). A cabinet's save state is the core's `RVSD`
container; netplay, movies and Lua are refused on it with
`MobileException.DualSystem`. **From v3.2.0 a disk game's own save persists**:
when the game has written to its disk (`diskIsDirty`), the game loop (once a
second) and every session-ending path (background, ROM switch, close) write
`diskImageBytes` atomically (`AtomicFile`) to
`filesDir/fds-saves/<identity>.fds.sav`, the desktop's layout. The flag is
cleared BEFORE the image is copied, so a disk write landing during the save sets
it again and the next flush catches it; a failed file write is retried by the
next once-a-second check. Each key has one owner (`SaveOwners`): the key moves
to the incoming controller on the main thread, with no I/O, in the same step
that swaps the running controller, so there is no moment in which the running
disk cannot be saved. The outgoing controller keeps the right to write its own
key for its final flush only until the new owner first writes it, so no flush
can put one game's disk in another's file, or an older image over a newer one
when the same disk is reopened (`SaveOwnersTest`). The next load builds from the pristine image and
calls `bootSavedDisk`, which boots the saved copy under the PRISTINE disk's
identity, so the save, the states, RA progress and overrides keep one key (loading
the saved file as the ROM would change it at the first disk write). A bad or
foreign file leaves the pristine disk in the drive and says so; from v3.8.2 it is
copied beside itself first (`<identity>.fds.sav.corrupt.bak`, then
`.corrupt.2.bak` and on), because the game's next disk write replaces it, and
when no copy can be made nothing is written for that session
(`restoreSavedDisk`). Before v3.2.0 the disk image
was not written back and a disk game's save was lost on close. Settings
gains **Cancel opposite directions** (neutral SOCD), default on, the desktop's
`[input] allow_opposing_directions = false`; off, `socdNeutral(mask, enabled =
false)` passes every mask through (`SocdTest` covers both). The device checks are
rows T1-T4, T8, T9 and T11 of `docs/mobile-v2.9.3-run-sheet.md`, all NOT RUN.

**Room-code / online netplay (v1.8.7).** Mobile netplay landed past the locked
MVP: alongside direct-IP / LAN play, the app hosts and joins **internet** matches
by sharing a short 6-char **room code**, traversing carrier-grade NAT (CGNAT) via
STUN discovery + UDP hole punching. The bridge exposes
`np_host_room(num_players, NpNetConfig) -> room code` / `np_join_room(room_code,
NpNetConfig)`; `NpNetConfig` carries the `signaling_url`, STUN servers, and an
optional TURN trio, overridable in Settings. The same signaling + coturn stack in
`deploy/` serves both this path and the browser path; the app ships with a
**placeholder** relay URL until the maintainer hosts it. The cone-NAT hole-punch
is end-to-end and loopback/mock-verified in CI; the symmetric-NAT TURN
relay-transport hand-off is now wired (`UdpTransport::from_relay` + `NpStatus.
relayed`, mock-TURN-verified by `relay_loopback`). Only a **live verify** — a
hosted coturn + two real cellular/symmetric-NAT devices — remains. See
`docs/netplay-webrtc.md` §2.5 and the **Mobile room-code checklist** in
`deploy/README.md`.

**Android 17 (v3.6.0, `T-ANDROID-API37`, `T-ANDROID-AUDIO-NONBLOCKING`).**
The app targets API 37. Three behaviours follow:

- **Local network permission.** Android 17 blocks traffic to and from local
  addresses for an app that targets 37 unless it holds the runtime permission
  `ACCESS_LOCAL_NETWORK` (the `NEARBY_DEVICES` group: UDP fails with `EPERM`,
  TCP times out). LAN / direct-IP **Host** and **Join** therefore go through
  `withLocalNetwork`, which asks `LocalNetworkAccess.decide(SDK_INT,
  targetSdkVersion, granted)`: below API 37, or for a lower target, it never
  asks (the permission does not exist there, and asking would be answered
  "denied"); otherwise it shows the system prompt and starts LAN play only on
  a grant. A refusal is shown in the netplay sheet, since the status line is
  drawn only on the idle screen. Room-code play is not asked for: `NatConnect`
  exchanges STUN-reflexive public addresses or a TURN relay, never a host
  candidate. A user-configured relay on a LAN address would be local traffic;
  that case is not handled. `LocalNetworkAccessTest` pins the decision, the
  manifest declaration, `targetSdk` and the wiring; run-sheet rows L1-L3.
- **Background audio.** Android 17 silences playback and refuses audio focus
  for an app with no visible activity and no while-in-use foreground service,
  without an exception. RustyNES plays only while started (on screen or in
  picture-in-picture); v2.7.4 already paused in `onStop`, and the loop now
  also refuses to start the track or ask for focus while `EmulatorHandle.visible`
  is false (`audioMayPlay`). No foreground service is added. Row L5.
- **Non-blocking audio.** `AudioPlayer.writeBytes` writes with
  `WRITE_NON_BLOCKING` through the `ByteBuffer` overload (the one valid for a
  `PCM_FLOAT` track), keeps what the track did not take (`AudioQueue`, bounded,
  oldest dropped first) and the loop sleeps `AudioPacer.delayNanos`: until the
  track holds about two NES frames (`targetFrames`), never more than two frames
  at once, and on the wall clock when the frame wrote no audio or the play head
  has stopped. The blocking write did the same pacing implicitly, on a shared
  `Dispatchers.Default` worker and uncancellably. `AudioPacingTest` runs the
  loop against a simulated DAC with millisecond truncation and 2 ms of
  scheduler jitter (no underrun after warm-up); the device drift check is L4.

**History: deferred by the v1.8.0 MVP**, and since landed: RetroAchievements
(Compose login UI over rcheevos) and Lua scripting, both in v1.8.6. The egui
debugger stays an optional sideload power-user overlay.

**Four screens by hand (v3.8.2, `T-MIRRORING-SETTING-HOSTS`).** A cartridge whose
header lacks the four-screen mark can be given four screens: Settings shows
"Four screens (this game)" while a game that could take them is loaded. The bridge
holds the rule (`NesController::set_four_screens`, `four_screens_available`; ADR
0031): not on a board with nametables of its own, a Vs. System, a disk or an NSF,
and not while a movie or netplay has the console. The app remembers it per game
(`game_config.json`, changed by one thread at a time and in the order of the taps;
the player is told when it cannot be written; one that is no JSON is copied to
`game_config.json.corrupt.bak` first) and sets it at the load, before the first frame. A save state
brings the setting it was made with, and the switch then shows that one. Shared with
iOS, which keeps a list of ROM identities in its defaults.
