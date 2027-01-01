# Build gotchas, frontend aliases, keys and WebAssembly

> Moved out of `AGENTS.md` (2026-11-14) to keep that file under agy's 24,000-byte rule-file limit. The content is verbatim, with one correction made in review (#663): the `full` feature list gains `memif`, and the backtick key is described as it has worked since v1.7.0; relative links in it were written relative to the repository root.
>
> **Read this file when the task runs `cargo clippy --fix`, the maximal native build, the default key map, or the WebAssembly / Pages build.**

## After `cargo clippy --fix`

```bash
# After any `cargo clippy --fix`, re-run clippy for EVERY feature combo (incl. retroachievements):
# --fix compiles only the active feature set, so it can strip cfg-gated code that another feature
# needs (bit PR #80: an `elidable_lifetime_names` autofix removed a `<'a>` the `retroachievements`
# `ra` param uses, breaking that build). Wasm clippy commands are in the "Frontend aliases, keys and WebAssembly" section below.
```

## Toolchain history

Toolchain is **Rust 1.101.0** pinned in `rust-toolchain.toml` (1.86 until v1.3.0, 1.96 until v3.0.1, 1.99 until v3.7.1, 1.100.0 in v3.7.1, 1.100.1 until v3.8.3). **The libretro buildbot follows the same pin**: `.gitlab-ci.yml`'s `RUSTUP_TOOLCHAIN` must equal `rust-toolchain.toml`'s `channel`, and CI's `libretro-cross` job fails if they differ, so move both in one change. v3.0.1 first held the buildbot on 1.96.0 (its image passed `-C ar`, a hard error from Rust 1.97), then lifted the hold once a test branch proved the image had dropped the flag (pipeline 119614, all 15 jobs on 1.99.0); every crate now inherits the workspace `rust-version`. A pushed branch gets its own buildbot pipeline, so test a toolchain move there before merging (`docs/agents/libretro.md`). CI runs the tests on the pinned toolchain across Linux/macOS/Windows.

**Every toolchain bump re-checks the x86-64 release code alignment (v3.7.5).**
The release workflow passes two LLVM internal options through `-C llvm-args`
(`-align-all-functions=6`, `-align-all-nofallthru-blocks=5`) as
`CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS`, in three files:
`release.yml`'s `Build release binary` step (the Linux asset only; Windows
stays plain), `pgo.yml`'s `pgo` job and, since v3.8.2, `ci.yml`'s relative
frame-time A/B, which has to time the code as it ships. They are deliberately not in
`.cargo/config.toml`, so local builds and the other builds of CI do not get them. CI's `lint` job
runs `.github/scripts/check-release-align.sh`, which fails if the values
differ, if one of the three mentions a `RUSTFLAGS` variable outside a comment
(it would override them), if `pgo.yml` moves off cargo-pgo 0.3.0, or if the
pinned rustc rejects them, so a bump whose LLVM dropped an option fails on its
own PR. A changed *effect* is silent, so on a bump also measure: build
`full_frame` with the default linker twice, once with
`RUSTFLAGS="-C target-cpu=x86-64"` and once with that plus the two options.
Both sides need the `RUSTFLAGS`, because it also replaces a user config's
`target-cpu` and any linker set through `rustflags` (such as
`-fuse-ld=mold`), and must do so identically. It does not replace a
`target.x86_64-unknown-linux-gnu.linker` key: unset that, or pass
`--config 'target.x86_64-unknown-linux-gnu.linker="cc"'` on both sides, so
both use the release job's default linker. Compare with criterion
baselines on a quiet host, as in `docs/performance.md`, "v3.7.5 release code
alignment". If alignment is no longer a gain on `nes_run_frame_*`, delete all three
entries (`release.yml`, `pgo.yml`, `ci.yml`; and the checker step) rather than carrying a loss. Placement also
shifts with ordinary code changes, not only toolchains, so read the release
cut's `ab_check.sh` A/B at this configuration too (aligned, `x86-64`, default
linker), not only at `native`. Also check whether
rustc now accepts the stable `-C min-function-alignment=64`
(rust-lang/rust#142824; 1.100.1 rejects it) and switch the function half to it
when it does.

## Frontend aliases, keys and WebAssembly

```bash
# Maximal NATIVE build — the "cargo --full equivalent" (#54): the `full` feature
# aggregates every native feature (retroachievements + scripting + script-ipc +
# hd-pack + debug-hooks + av-record + memif, additive on top of the default set). It is
# purely opt-in (shipped/default build + core unchanged). Aliases in .cargo/config.toml:
cargo full-run path/to/rom.nes                           # run the maximal native binary (alias ends in `--`, so flags forward, e.g. `cargo full-run --fullscreen rom.nes`)
cargo full-build                                         # build it (= --release -p rustynes-frontend --features full)
cargo full-native                                        # same, tuned for THIS CPU (release-native + target-cpu=native; not portable; target/release-native/rustynes)
cargo full-v3                                            # same, for an x86-64-v3 PC (the whole level, not just AVX2; release-v3; target/release-v3/rustynes)
cargo full-baseline                                      # same, pinned to target-cpu=x86-64 (what releases ship; the A/B baseline -- a user cargo config can make plain full-build native)
# WASM-only features (script-wasm, browser-cheevos, wasm-canvas) are excluded by design.
# Default keys P1: arrows = D-pad, Z = A, X = B, Enter = Start, RShift = Select.
# Default keys P2: WASD = D-pad, Q = A, E = B, P = Start, R = Select (L before v2.7.3).
# Famicom microphone: hold N (M before v2.7.3). M toggles the menu bar.
# System: Esc = quit, F1 = save state, F4 = load state, F5 (held) = rewind,
# F2 = reset, F3 = power-cycle, F12 = open ROM, F9 = FDS disk-swap, ` = RetroAchievements read-out (compact/long);
# the debugger panels open from the Debug menu.
# F6/F7/F8 = TAS movie record/play/branch. Drag-and-drop a .nes/.fds to load.
# USB gamepads auto-bind to P1 (Xbox-style: South=A, West=B, Start, Back/Select, DPad).

# WebAssembly frontend — needs `trunk` + the wasm32 target (auto-installed from
# rust-toolchain.toml). Run from crates/rustynes-frontend/web:
#   trunk serve                                          # dev server
#   trunk build --release                                # wasm-winit (default)
#   trunk build --release --no-default-features --features wasm-canvas  # lightweight embed
# wasm clippy gates (CI): cargo clippy -p rustynes-frontend --target wasm32-unknown-unknown
#   --lib --bins -- -D warnings   (and again with --no-default-features --features wasm-canvas)
# GOTCHA: web/Trunk.toml pins the wasm-bindgen CLI version, which MUST exactly match the
#   wasm-bindgen LIBRARY in Cargo.lock (grep -A1 'name = "wasm-bindgen"' Cargo.lock). A
#   mismatch fails `trunk build` (and the Pages deploy) at the wasm-bindgen step, but wasm
#   clippy still passes — so bump the pin whenever a resolve moves the library version.
# CI deploy: .github/workflows/web.yml ("Deploy Pages (demo + docs)") publishes BOTH the
#   playable demo (root) and the workspace rustdoc (/api/) to GitHub Pages from the
#   "GitHub Actions" source: https://doublegate.github.io/RustyNES/ + /api/.
```

**naga accepts WGSL that Chrome's WebGPU rejects: a passing shader test does not prove the web demo draws (v3.8.1, found 2026-12-21).** The display shader called `textureSample` after a per-pixel `return` for the letterbox bars. WGSL allows implicit-derivative sampling only in uniform control flow; naga's validator (the `shader_parses_and_validates` tests, and native wgpu) let it through, Chrome's Tint did not, and the live demo logged "'textureSample' must only be called from uniform control flow" and then an invalid `nes-pipeline` on every frame (184 warnings), with no picture. A Chrome compile of all 11 built-in shaders (`device.createShaderModule` + `getCompilationInfo` on the extracted sources) failed 4 before the fix and 0 after. The fix is `textureSampleLevel(.., 0.0)` (single-mip textures, same pixels); `gfx::tests::shaders_take_no_implicit_derivatives` pins it by walking naga's parsed module (no `ImageSample` with an implicit level, no `Derivative`), because naga's validator does not reject it. Any new built-in shader goes into that test's list. To see what the browser says, open the page with the devtools console, or compile the WGSL in Chrome as above.

**On the web, a configured surface is not a sized canvas (v3.8.1, found the same day).** With the shaders compiling, the demo still showed flat grey: a Chrome probe on `GPUCanvasContext.configure` and the canvas `width` setter logged one `configure`, `width=1` and nothing more. `Gfx::new` configures from `window.inner_size()`, which is 1x1 before layout, and winit 0.30 applies `request_inner_size` to the canvas's CSS itself, so its resize observer reports no change and no `Resized` reaches `gfx.resize`; wgpu's WebGPU backend takes the canvas's drawing-buffer size from the surface configuration, so every frame was one pixel stretched to 768x720. The fix compares `inner_size()` with the configuration at each wasm `RedrawRequested` and resizes when they differ (after it: `width=768`, a second `configure`, the picture drawn). To check a web build, `trunk build` and load a test ROM in a browser; the console alone does not show this.
