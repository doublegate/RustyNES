# Fact sheet: RustyNES v3.8.0 shared-core architecture for the phone apps

Every name and number below was checked against the RustyNES source tree at
v3.8.0 (crates/*/Cargo.toml, crates/rustynes-mobile/src/lib.rs, android/,
ios/project.yml). Use ONLY these labels. Do not add any other name, number,
version or claim.

Drawing title: "RustyNES v3.8.0 - one core, two phone apps"
Drawing number: "RNE-MOB-001"
Subtitle: "Shared-core architecture of the Android and iOS apps"

## Layer 1 (top): the two apps (they are not Rust crates)

- Box "android/ - Jetpack Compose app (Kotlin)"
  - "Material 3 UI, touch overlay, hardware gamepads"
  - "audio: Kotlin AudioTrack"
  - "minSdk 26 / targetSdk 37"
- Box "ios/ - SwiftUI app (Swift)"
  - "touch controls, GameController"
  - "audio session: AVAudioSession (Swift side)"
  - "deployment target iOS 17.0"

## Layer 2: how each app reaches the Rust

- Android app -> rustynes-mobile: "UniFFI-generated Kotlin (NesController)"
- iOS app -> rustynes-mobile: "UniFFI-generated Swift (NesController)"
- Android app -> rustynes-android: "JNI"
- iOS app -> rustynes-ios: "C ABI: rustynes_ios.h"

## Layer 3: platform crates (only the glue the bindings cannot carry)

- Box "rustynes-android" : "wgpu on a SurfaceView (opt-in GPU renderer)", "built as librustynes_android.so"
- Box "rustynes-ios" : "wgpu to Metal (CAMetalLayer)", "CoreAudio sink (cpal)", "built as librustynes_ios.a"
- Both use box "rustynes-gfx-shaders" : "shared WGSL shaders"
- Both depend on rustynes-mobile.

## Layer 4: the shared bridge

- Box "rustynes-mobile - the shared bridge"
  - "class NesController, #[uniffi::export]"
  - methods: "load_rom", "run_frame", "drain_audio", "set_buttons", "save_state", "load_state", "rom_identity"
  - "ROM buffers capped at 16 MiB"
  - "profile release-mobile: panic = unwind"
- rustynes-mobile drives these crates (small boxes in a row):
  - "rustynes-gamedb - load-time corrections"
  - "rustynes-netplay - rollback netplay"
  - "rustynes-script - Lua"
  - "rustynes-ra - RetroAchievements" (rustynes-ra uses "rustynes-cheevos - rcheevos (C)")
  - "rustynes-hdpack - HD packs"

## Layer 5 (bottom): the core

- Box "rustynes-core - #![no_std] + alloc"
  - "deterministic: same seed + ROM + input = bit-identical picture and sound"
  - "uses rustynes-cpu, rustynes-ppu, rustynes-apu, rustynes-mappers"
- rustynes-mobile, rustynes-gamedb, rustynes-netplay and rustynes-script depend on rustynes-core.

## Facts strip (bottom or side panel)

- "265 mapper families"
- "AccuracyCoin 147/147"
- "emulation epoch 14"
- ".rns save states load on desktop, Android and iOS"
- "Not on the phones at v3.8.0: ghost racing, the two v3.8.0 emulation switches, a hand-set FourScreen"

## Arrow rule

An arrow points from a part to the part it uses (its dependency).
