# Build and tooling

**References:** Phase 1 toolchain decisions; `docs/architecture.md` §Workspace shape. Checked against `Cargo.toml`, `rust-toolchain.toml` and `.github/` at v3.8.0.

## Toolchain

- **Rust edition**: 2024.
- **MSRV (minimum supported Rust version)**: 1.100, the pinned toolchain, for every crate. The libretro buildbot builds on the same toolchain (`RUSTUP_TOOLCHAIN` in `.gitlab-ci.yml`, which CI's `libretro-cross` checks against `rust-toolchain.toml`); v3.0.1 held its seven crates at 1.96 for one day, until a test pipeline showed the build image no longer passed `-C ar`. (History: 1.86 until v1.3.0 "Bedrock", which moved to 1.96 for the edition-2024 + egui 0.34.3 / wgpu 29 / rfd 0.17.2 dependency tier; 1.96 until v3.0.1; 1.99 until v3.7.1.)
- **Channel**: the pinned `1.100.1` stable release — *not* a floating `stable`. `rust-toolchain.toml` is the single source of truth: every GitHub Actions job resolves its toolchain from that file (`.github/actions/rust-setup` parses the `channel` and fails closed if it cannot), and local builds pick it up automatically as a directory override. **The libretro buildbot uses the same toolchain**: `RUSTUP_TOOLCHAIN` in `.gitlab-ci.yml` (which outranks the file) must equal the pin, and CI's `libretro-cross` job fails if the two differ, so a pin move edits both files in one change. There is no `toolchain:` version literal anywhere in `.github/`. (Until v3.0.1 the buildbot was a 1.96.0 exception, because its build image passed `-C ar`, a hard error from Rust 1.97; the image dropped the flag on 2026-09-03, and `rust-toolchain.toml` keeps the two-line fix should it return.)
- **Nightly** is used for exactly one thing: `cargo fuzz`, which requires it for the sanitizer flags it threads through `rustc` (`cargo +nightly fuzz run <target>` — see `fuzz/README.md`). CI's `fuzz` job builds the 11 targets with nightly and runs each for a fixed number of inputs from a fixed seed; the fuzz crate is its own workspace, so the pin does not apply to it. No build, test, lint, docs, release, or packaging path uses nightly. (`toolchain-canary.yml` also builds the workspace on current stable and beta once a week, as an early warning and not a gate.)
- **Targets supported**: `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`. Tier 2: `aarch64-unknown-linux-gnu`. Cross-compile targets declared in `rust-toolchain.toml` (auto-installed): `thumbv7em-none-eabihf` (the `no_std` chip-stack gate) and `wasm32-unknown-unknown` (browser). Android arm64/arm/x86_64 via `cargo ndk` (arm64 and x86_64 by default; see `docs/android.md`). iOS `aarch64-apple-ios` and the Simulator targets via `scripts/build-ios-xcframework.sh` (`docs/ios.md`). The libretro core's targets are the buildbot's (`.gitlab-ci.yml`, `docs/libretro/architecture.md`). The `x86_64-apple-darwin` release target was retired (ADR 0009).

## Workspace layout

At v3.8.0 (the `crates/` directory; every crate but `rustynes-cosim` is a
workspace member):

```text
Cargo.toml                  # workspace manifest (default member: rustynes-libretro)
rust-toolchain.toml         # pin 1.100.1 stable + thumbv7em + wasm32 targets
crates/
├── rustynes-core/               # public re-exports + Nes facade + scheduler + save state
├── rustynes-cpu/                # 2A03 CPU
├── rustynes-ppu/                # 2C02 PPU
├── rustynes-apu/                # 2A03 APU
├── rustynes-mappers/            # cartridge parsing + mapper trait + implementations
├── rustynes-gamedb/             # per-game load-time corrections (every platform)
├── rustynes-netplay/            # GGPO-style rollback session core (transport-agnostic)
├── rustynes-cheevos/            # RetroAchievements FFI over vendored rcheevos
├── rustynes-ra/                 # RetroAchievements session state (native-only)
├── rustynes-script/             # Lua engine (mlua native / piccolo wasm)
├── rustynes-gfx-shaders/        # shared WGSL presentation shaders (desktop + Android + iOS)
├── rustynes-hdpack/             # HD-pack loader + compositor + HD audio
├── rustynes-probe/              # deterministic re-simulation probe (first divergence)
├── rustynes-mcp/                # MCP server over the headless core
├── rustynes-dap/                # Debug Adapter Protocol server and GDB stub
├── rustynes-mobile/             # shared mobile UniFFI bridge (Android + iOS)
├── rustynes-android/            # cfg-gated Android JNI / wgpu-SurfaceView glue
├── rustynes-ios/                # cfg-gated iOS wgpu-to-Metal + CoreAudio glue (C ABI)
├── rustynes-libretro/           # the libretro core (RetroArch)
├── rustynes-frontend/           # rustynes binary (winit + wgpu + cpal + egui)
├── rustynes-test-harness/       # test ROM runner, golden compare, doc audits
└── rustynes-cosim/              # HDL co-simulation oracle (outside the workspace)
crates/*/benches/           # criterion benches (seven crates)
tests/                      # third-party test ROMs (tests/roms/) and the test plan
fuzz/                       # 11 cargo-fuzz targets (their own workspace, nightly)
```

A bare `cargo build` from the root builds only `rustynes-libretro`
(`default-members`), because the libretro buildbot runs it unscoped; use
`--workspace` or `-p <crate>` for everything else.

## Common commands

| Action | Command |
|--------|---------|
| Build everything | `cargo build --workspace` |
| Build release frontend | `cargo build --release -p rustynes-frontend` |
| Run frontend | `cargo run --release -p rustynes-frontend -- path/to/rom.nes` |
| Unit tests | `cargo test --workspace` |
| Test ROM suite | `cargo test --workspace --features test-roms` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| Format check | `cargo fmt --all --check` |
| Format apply | `cargo fmt --all` |
| Generate docs | `cargo doc --workspace --no-deps --open` |
| Bench | `cargo bench --workspace` |
| Fuzz (one harness) | `cargo +nightly fuzz run cartridge_parse` |

## Cargo features of the binary

`rustynes-frontend`'s `[features]` at v3.8.0. Never build with
`--all-features`: `scripting` (mlua, native) and `script-wasm` (piccolo) are
mutually exclusive backends of `rustynes-script`; CI lints each combination it
names explicitly.

| Feature | Default | What it adds |
| --- | --- | --- |
| `wasm-winit` | yes | the browser build's winit path (`wasm-canvas` is the alternative) |
| `emu-thread` | yes | single-player frames on their own thread, off the event loop (native) |
| `help-tui` | yes | the terminal help viewer (the styled `--help` is unconditional) |
| `gpu-timing` | yes | GPU pass timing for the Performance panel, when the adapter offers timestamp queries; presentation-only |
| `race-online` | yes (v3.8.0) | the daily challenge, shared races and result boards on the hosted service, off until the player turns it on (`[race] online`); local racing does not need it |
| `retroachievements` | no | RetroAchievements (`rustynes-cheevos`, `rustynes-ra`) |
| `scripting` | no | native Lua (`rustynes-script`, mlua) |
| `script-ipc` | no | the Lua `comm.*` table: TCP, HTTP, WebSocket and shared memory, done by the host (implies `scripting`) |
| `script-wasm` | no | experimental browser Lua (piccolo; ADR 0012) |
| `hd-pack` | no | HD packs (`rustynes-hdpack`) |
| `debug-hooks` | no | an alias for the core telemetry the frontend already enables |
| `guest-profiler` | no | the guest 6502 profiler under the CPU panel (v3.7.4) |
| `av-record` | no | A/V recording through an external `ffmpeg` |
| `memif` | no | the speedrun memory-export interface (`--memif`, `docs/memory-export-interface.md`) |
| `browser-cheevos` | no | casual-only RetroAchievements in the browser build, through an rcheevos wasm bridge |
| `full` | no | `retroachievements`, `scripting`, `script-ipc`, `hd-pack`, `debug-hooks`, `av-record`, `memif`, `guest-profiler`: what `release.yml` ships (since v2.9.7) and the `full-*` aliases build |

`rustynes-script` has `mlua-backend` (default), `script-wasm`, `script-ipc`,
`script-sqlite` and `lua-debug`, which loads Lua's `debug` library for the DAP
debugger (one `unsafe` block, ADR 0052).

## Linting policy

`Cargo.toml` workspace-level lints:

```toml
[workspace.lints.rust]
unsafe_code = "warn"
missing_docs = "warn"
unexpected_cfgs = { level = "warn", check-cfg = ["cfg(coverage)"] }

[workspace.lints.clippy]
pedantic = { level = "warn", priority = -1 }
nursery  = { level = "warn", priority = -1 }
undocumented_unsafe_blocks = "warn"
module_name_repetitions = "allow"
similar_names = "allow"
must_use_candidate = "allow"
missing_errors_doc = "allow"
missing_panics_doc = "allow"
```

The chip stack carries no `unsafe`. The crates that do are the hosts and FFI
shims: `rustynes-frontend`, `rustynes-cheevos`, `rustynes-libretro` (the C
ABI), `rustynes-android`, `rustynes-ios`, `rustynes-cosim` (its C entry
points; outside the workspace) and one block of `rustynes-script` (behind its
`lua-debug` feature); each site carries a `// SAFETY:` comment.

CI enforces `clippy --all-targets -- -D warnings`. Local development: developers can `#[allow]` per-call but should justify in a code comment.

## Formatting

`rustfmt` with default settings; `rustfmt.toml` sets only `edition = "2021"` and `newline_style = "Unix"`. (This line named `imports_granularity = "Crate"` until v3.8.0; that is a nightly-only option, and the file does not set it.)

## Profiles

```toml
[profile.dev]
opt-level = 1                  # debug builds usable for emulator dev (1 fps else)
overflow-checks = true

[profile.release]
opt-level = 3
lto = "fat"                    # "thin" until the 2026-06-12 performance pass (docs/benchmarks.md)
codegen-units = 1
panic = "abort"
overflow-checks = false        # disabled for speed

[profile.bench]
inherits = "release"
debug = true                   # for perf/flamegraph

[profile.release-mobile]       # the Android and iOS libraries: a panic unwinds to the FFI guards
inherits = "release"
panic = "unwind"

[profile.release-native]       # also release-v3 and release-baseline: the CPU-target
inherits = "release"           # variants the `full-*` cargo aliases build
```

## Dependencies

See `Cargo.toml` files per crate. Key choices:

- **`bitflags`** for CPU status flags + PPU control bits.
- **`thiserror`** 2.x for typed error enums. Derives `core::error::Error` (Rust 1.81+) — works in `no_std`. Workspace pin: `default-features = false` so the chip stack stays no_std-clean; `rustynes-frontend` and `rustynes-core`'s `std` feature opt back in to `thiserror/std`.
- **`libm`** 0.2 (no_std soft-float math) — pulled by `rustynes-apu` for `expf` when the `rustynes-apu/std` feature is off.
- **`serde`** (optional, behind `rustynes-core`'s `serde` feature). Save states are the core's own `.rns` section container, not a serde format.
- **`lz4_flex`** 0.14 (save-state / rewind delta compression).
- **`winit`** 0.30 + **`wgpu`** 30 + **`naga`** 30 + **`cpal`** 0.18 + **`egui`** / **`egui-wgpu`** 0.38 + **`rfd`** 0.18 + **`gilrs`** 0.11 for the frontend (versions as `Cargo.toml` declares them at v3.8.0).
- **`mlua`** 0.12 (vendored Lua 5.4, native scripting) / **`piccolo`** 0.3.3 (pure-Rust wasm Lua backend, ADR 0012) — mutually exclusive.
- **`zip`** 9, **`sha1`** / **`md-5`** 0.11 (movie / interchange hashing).
- Mobile: **`uniffi`** 0.33 (`rustynes-mobile`); **`jni`** 0.22, **`android_logger`** 0.15 (`rustynes-android`); **`pollster`** 1.0 and **`wgpu`** 30 (`rustynes-android`, `rustynes-ios`); **`cpal`** 0.18 (`rustynes-ios`).
- libretro: **`rust-libretro`** 0.3.2 over a vendored, patched `rust-libretro-sys` (`vendor/`, `docs/libretro/architecture.md`).
- **`criterion`** 0.8 + **`proptest`** + **`insta`** as dev-deps.

No runtime async (`tokio`/`async-std`) in the emulator core — it is synchronous; the cpal callback runs on its own thread without async. (Netplay signaling uses a small blocking `tungstenite` worker in the frontend, outside the deterministic core.)

### `no_std + alloc` migration *(complete)*

The chip stack — `rustynes-cpu`, `rustynes-ppu`, `rustynes-apu`, `rustynes-mappers`, `rustynes-core` —
is `#![no_std]` + `extern crate alloc;` (Track C5, post-v0.9.0). `rustynes-frontend`
stays `std` because it depends on `wgpu` / `winit` / `cpal` / `egui`.

CI gates this via a dedicated `no_std` job that cross-compiles
`rustynes-core` to a bare-metal embedded target:

```bash
rustup target add thumbv7em-none-eabihf
cargo build -p rustynes-core --target thumbv7em-none-eabihf --no-default-features
```

`rustynes-core`'s `default = ["std"]` cargo feature propagates `std` to its
host-only deps (`lz4_flex`, `sha2`, `thiserror`) and to `rustynes-apu/std`
(which gates `f32::exp` vs `libm::expf` in the mixer's filter-coefficient
init). Desktop builds are unchanged.

To check your changes don't regress the migration, grep for `use std::`
in the chip crates — only the test / bench / example harnesses should hit:

```bash
grep -rn '^use std::' crates/rustynes-{core,cpu,ppu,apu,mappers}/
```

Run the CI gate locally before committing chip-crate changes:

```bash
cargo build -p rustynes-core --target thumbv7em-none-eabihf --no-default-features
```

## Files in `.github/`

- `actions/rust-setup/action.yml` — shared composite action (toolchain +
  Linux wgpu/winit/cpal deps + cargo cache) used by the Rust workflows, so
  the setup steps + the apt package list live in exactly one place.
- `workflows/ci.yml` — lint (fmt + clippy + rustdoc on the pinned 1.100.1
  toolchain, so the gate matches local) + the cross-platform test matrix +
  test-roms + no_std + wasm32 clippy + the frame-time bench gate (an
  absolute 10 ms ceiling and a same-runner base-vs-HEAD A/B that fails above
  10% slower; `docs/benchmarks.md` §7) + the fuzz job. Runs the
  feature-combo clippy gates (`scripting`, `hd-pack`, `retroachievements`, and
  both wasm flavours) — never `--all-features` (the `scripting`/mlua and
  `script-wasm`/piccolo backends are mutually exclusive). Skips
  entirely on documentation-only pushes (`paths-ignore`), and cancels
  superseded PR runs (`concurrency`).
- `workflows/android.yml` — `cargo ndk` cross-compiles `rustynes-mobile` +
  `rustynes-android`, generates the UniFFI Kotlin
  bindings once, and runs the Gradle build on those (`-PrustynesPrebuiltLibs`) (AGP 9.5.3 / Gradle 9.9.4 / compileSdk 37.1
  / targetSdk 37 / minSdk 26 at v3.8.0). See `docs/android.md`.
- `workflows/ios.yml` — the xcframework and an unsigned Simulator build of
  the Swift app; called by `release-auto.yml` for every release, never on a
  pull request; the TestFlight upload is skipped until signing secrets exist.
  See `docs/ios.md`.
- `workflows/release.yml` — tag-triggered (`v*`), builds the per-platform
  release binaries (`--features full` since v2.9.7) and attaches them to the
  GitHub Release (it never writes the release body — see the anti-clobber note
  in the workflow).
- `workflows/web.yml` — deploys the wasm32 frontend to GitHub Pages; build +
  size-budget gate run on PRs (paths-filtered to build inputs), deploy only
  on `main`.
- The others at v3.8.0: `release-auto.yml` (tags and publishes a release once
  a version bump is green on `main`, then calls `release.yml` / `ios.yml`), `feature-powerset.yml`,
  `pgo.yml`, `security.yml`, `toolchain-canary.yml`, `hosted.yml`,
  `cache-cleanup.yml`, `preview-env-cleanup.yml` and `antigravity-review.yml`;
  each file's header says what it does. The libretro buildbot's recipe is
  `.gitlab-ci.yml`, checked by CI's `libretro-cross` job.
- `ISSUE_TEMPLATE/bug_report.md` and `feature_request.md` — issue templates.
- `PULL_REQUEST_TEMPLATE.md` — PR checklist.

## Local dev environment

- Linux (Wayland or X11): no system deps beyond a working Rust toolchain. `wgpu` finds Vulkan via `libvulkan` (any vendor).
- macOS: Xcode command-line tools.
- Windows: MSVC build tools + Windows 10+ SDK. Vulkan SDK *not* required (wgpu uses D3D12 by default).

## The documentation handbook

This site is built by [Zensical](https://zensical.org/) from `mkdocs.yml` and the repository's
`docs/` tree (Material for MkDocs until v3.8.1). Build it in a virtual environment with the pinned
versions, never with a bare `zensical build`:

```bash
python3 -m venv .venv
.venv/bin/pip install -r scripts/docs-site-requirements.txt
.venv/bin/python3 scripts/build_docs_site.py --site-dir site   # finds the venv's zensical
python3 -m http.server -d site 8000   # http://localhost:8000/ (the footer links expect /RustyNES/)
```

`scripts/build_docs_site.py` copies `docs/` to `.cache/docs-site/`, rewrites links that leave
`docs/` into GitHub URLs and turns each light/dark `<picture>` into the theme's `#only-light` /
`#only-dark` images (two steps Zensical, which runs no MkDocs hooks, cannot do itself), then runs
`zensical build --strict`: a broken link or a missing image fails the build. CI runs the same
script in `web.yml`.

## Diagrams

Every Mermaid diagram is a source, `docs/images/<document>/<name>.mmd`, rendered to
`<name>-light.svg` and `<name>-dark.svg` beside it and embedded with a `<picture>`, so it follows
the page theme on GitHub and in the handbook (v3.8.1, `T-DOCS-MERMAID-IMAGES`; the rules are in
[`images/STYLE.md`](images/STYLE.md), "Mermaid"). The renderer is pinned in
`docs/images/mermaid-cli/package-lock.json` and installed beside it; text is measured in DejaVu
Sans, so have it installed (`fonts-dejavu-core` on Debian or Ubuntu):

```bash
npm ci --prefix docs/images/mermaid-cli --ignore-scripts
docs/images/mermaid-cli/node_modules/.bin/puppeteer browsers install chrome-headless-shell
python3 docs/images/apply_mermaid_style.py          # class and style lines of every source
python3 docs/images/render_mermaid.py               # both SVGs of every source
python3 docs/images/render_mermaid.py --check       # what CI's `mermaid` job runs
```

`--check` fails on an SVG that differs from a fresh render, a source no `<picture>` embeds, a
rendered pair whose source is gone, or an inline ```` ```mermaid ```` block in a living Markdown
file; on a failure CI keeps the fresh renders as the `mermaid-renders` artifact.

## Open questions

- **MSRV bumps.** Plan: bump only when a dependency requires it; document in `CHANGELOG.md`.
- **`-Cpanic=abort` vs unwind.** Settled per host: the desktop and web builds abort (smaller, slightly faster); the libretro core and the mobile libraries unwind (`release-mobile`, the libretro `Makefile`), so a panic stops at their FFI boundary instead of taking the host app down.
- **`unsafe` audit.** Settled as the rule above: none in the chip stack, a `// SAFETY:` comment on every site elsewhere (`undocumented_unsafe_blocks`).
