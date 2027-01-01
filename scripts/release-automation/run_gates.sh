#!/usr/bin/env bash
# run_gates.sh — run the lint, build and test gates CI runs, locally, one cargo
# job at a time, and print one PASS/FAIL line per gate.
#
# Not transcribed: ci.yml's `bench` (a relative frame-time A/B against the PR
# base), `fuzz` (nightly cargo-fuzz, its own workspace), `coverage`
# (cargo-llvm-cov with a 70% floor) and `libretro-cross` (cross toolchains);
# CI runs those. (Its first header said "every Rust gate", which was not true;
# CodeRabbit on #604.)
#
# Why this exists: CI's gate set is spread across `.github/workflows/ci.yml`,
# and the invocations that catch real defects are the ones a habitual local
# `cargo clippy --workspace` never reaches: each feature set of the frontend
# (`--all-targets` lints DEFAULT features only, so a cfg-gated module is unlinted
# until a command names its feature), both wasm32 builds (unreachable from a
# native target), the trace features of `rustynes-core`, the `no_std` thumbv7em
# build, and the cosim crate, which `--workspace` does not include. The list
# below was transcribed from ci.yml for the v3.2.0 cut. When ci.yml gains a
# gate, add it here in the same change: scripts/ci/workflow_audit.py (v3.8.3) reads
# both files and fails on a check of ci.yml's code jobs that is missing here. It found
# fifteen on its first run.
#
# Every `cargo test` runs through scripts/ci/isolated-home.sh, as in ci.yml: a scratch
# home, so that no test reads or writes the settings of whoever runs this.
#
# It never stops early: a red gate is reported and the next one still runs, so
# one invocation gives the whole picture. Each gate's full output goes to its
# own log; the summary names the log of every failure.
#
# Usage:
#   scripts/release-automation/run_gates.sh                 # everything
#   scripts/release-automation/run_gates.sh --only clippy   # gates whose name matches a regex
#   scripts/release-automation/run_gates.sh --no-roms       # skip the ROM suites (the slow part)
#   GATES_LOG_DIR=/path scripts/release-automation/run_gates.sh
#
# The `test-roms-commercial` gate runs only when local dumps are staged under
# `tests/roms/external/` (gitignored; see AGENTS.md "Never commit commercial
# Nintendo ROMs"). Without them it is reported as SKIP, never as PASS.
#
# Exit status: 0 when every gate that ran passed, 1 otherwise.
set -u

root=$(git rev-parse --show-toplevel 2>/dev/null) || { echo "run_gates.sh: not inside a git checkout" >&2; exit 2; }
cd "$root" || exit 2

only=""
roms=1
while [ $# -gt 0 ]; do
  case "$1" in
    # `shift 2` with one argument left fails WITHOUT shifting, and without
    # `set -e` the loop would then spin forever (CodeRabbit on #605).
    --only)
      [ $# -ge 2 ] || { echo "run_gates.sh: --only needs a regex" >&2; exit 2; }
      only="$2"; shift 2 ;;
    --no-roms) roms=0; shift ;;
    -h|--help) sed -n '2,/^# Exit status/p' "$0"; exit 0 ;;
    *) echo "run_gates.sh: unknown argument '$1'" >&2; exit 2 ;;
  esac
done

log_dir="${GATES_LOG_DIR:-${TMPDIR:-/tmp}/rustynes-gates}"
mkdir -p "$log_dir"
echo "HEAD $(git rev-parse --short HEAD) $(git branch --show-current), logs in $log_dir"

# What was set while looking for a fault must not decide a release (v3.8.4): a coverage
# filter runs one dump and passes, INSTA_UPDATE rewrites the snapshot that should have
# failed, and other names change the emulated machine. Three say only how much to run at
# once and where a file is. Whatever else a gate needs, it sets itself.
while IFS= read -r name; do
  case "$name" in RUSTYNES_COVERAGE_JOBS|RUSTYNES_FDS_BIOS|RUSTYNES_DAP_FIXTURES) continue ;; esac
  echo "run_gates.sh: $name is set, and is left out of the gates"
  unset "$name"
done < <(compgen -e | grep -E '^(RUSTYNES|INSTA|PROPTEST|WASM)_' || true)
export INSTA_UPDATE=no

failed=0
ran=0
gate() {
  local name="$1"; shift
  if [ -n "$only" ] && ! [[ "$name" =~ $only ]]; then return; fi
  local t0=$SECONDS
  # `cargo test`, also behind `env NAME=VALUE...`, whose settings go in with it.
  local words=("$@")
  while [ "${words[0]:-}" = env ] || [[ "${words[0]:-}" =~ ^[A-Za-z_][A-Za-z0-9_]*= ]]; do words=("${words[@]:1}"); done
  if [ "${words[0]:-} ${words[1]:-}" = "cargo test" ]; then
    set -- env "RUNNER_TEMP=$log_dir" bash scripts/ci/isolated-home.sh "$@"
  fi
  "$@" > "$log_dir/$name.log" 2>&1
  local rc=$?
  ran=$((ran + 1))
  if [ $rc -eq 0 ]; then
    echo "GATE $name: PASS ($((SECONDS - t0))s)"
  else
    failed=$((failed + 1))
    echo "GATE $name: FAIL rc=$rc ($((SECONDS - t0))s) -- $log_dir/$name.log"
  fi
}
skip() {
  if [ -n "$only" ] && ! [[ "$1" =~ $only ]]; then return; fi
  echo "GATE $1: SKIP ($2)"
}

cosim=crates/rustynes-cosim/Cargo.toml

gate citation-scan python3 -I scripts/provenance/citation_scan.py --check
# The tools' own tests that ci.yml's lint job runs; no build, about a minute together.
gate workflow-audit-test python3 -B scripts/ci/test_workflow_audit.py
gate workflow-audit python3 -B scripts/ci/workflow_audit.py
gate platform-filter .github/scripts/check-platform-filter.sh
gate release-align bash .github/scripts/check-release-align.sh
gate release-run-test python3 -B scripts/ci/test_release_run.py
gate pgo-gate-test python3 -B scripts/pgo/test_gate.py
gate bench-ceiling-selftest bash scripts/bench_regression_check-selftest.sh
gate review-helpers-selftest bash scripts/ci/review-helpers-selftest.sh
gate macos-app-selftest bash scripts/package/macos-app-selftest.sh
gate figure-test python3 -IB docs/images/test_figure_scripts.py
gate mermaid-style python3 -IB docs/images/apply_mermaid_style.py --check
gate web-perf-tools-test python3 -B scripts/perf/test_web_perf_tools.py
gate coverage-test python3 -B scripts/ci/test_coverage.py
gate api-compat-test python3 -B scripts/ci/test_api_compat.py
gate api-signatures-test python3 -B scripts/ci/test_api_signatures.py
# v3.8.3: minutes, and needs `cargo install cargo-semver-checks --version 0.52.0 --locked`.
gate api-compat python3 -B scripts/ci/api_compat.py
gate ra-proxy-test python3 -B scripts/cheevos/test_auth_proxy_stub.py
gate bench-gate-selftest bash scripts/bench_relative_check-selftest.sh
gate merge-ready-selftest bash scripts/ci/pr-merge-ready-selftest.sh
gate ab-check-selftest bash scripts/perf/ab_check-selftest.sh
gate agy-review-selftest bash scripts/agy-review-selftest.sh
gate homebrew-ci-selftest bash scripts/ci/homebrew-ci-selftest.sh
gate race-bench-test python3 -B scripts/perf/test_race_bench.py
gate coverage-tool-test python3 -I scripts/coverage/test_coverage.py
gate citation-scan-test python3 -I scripts/provenance/test_citation_scan.py
gate docs-site-test python3 -B scripts/test_build_docs_site.py
gate rustdoc-theme-test python3 -B scripts/test_rustdoc_theme.py
gate wiki-fetch-test python3 -I scripts/test_download_missing_nesdev_pages.py
gate web-harness-test python3 -B tests/web/test_harness.py
# ci.yml's jobs about documents, where the tool is installed.
if command -v pre-commit >/dev/null; then
  gate markdownlint pre-commit run markdownlint --all-files
else
  skip markdownlint "no pre-commit"
fi
if command -v reuse >/dev/null; then
  gate reuse reuse lint
elif command -v uvx >/dev/null; then
  gate reuse uvx reuse lint
else
  skip reuse "neither reuse nor uvx"
fi
if [ -d docs/images/mermaid-cli/node_modules ]; then
  gate mermaid python3 -IB docs/images/render_mermaid.py --check
else
  skip mermaid "docs/images/mermaid-cli is not installed"
fi
gate fmt cargo fmt --all --check
gate fmt-cosim cargo fmt --manifest-path "$cosim" --check
gate clippy-workspace cargo clippy --workspace --all-targets -- -D warnings
gate clippy-cosim cargo clippy --manifest-path "$cosim" --all-targets -- -D warnings
gate clippy-cosim-all cargo clippy --manifest-path "$cosim" --all-targets --all-features -- -D warnings
for f in cpu-boot-trace irq-timing-trace ppu-state-trace ppu-fetch-trace guest-profiler; do
  gate "clippy-core-$f" cargo clippy -p rustynes-core --all-targets --features "$f" -- -D warnings
done
gate clippy-servers-profiler cargo clippy -p rustynes-mcp -p rustynes-dap --all-targets --features rustynes-mcp/guest-profiler,rustynes-dap/guest-profiler -- -D warnings
gate clippy-frontend-profiler cargo clippy -p rustynes-frontend --all-targets --features guest-profiler -- -D warnings
gate clippy-script cargo clippy -p rustynes-script --all-targets --features script-sqlite,script-ipc -- -D warnings
gate clippy-dap-no-lua cargo clippy -p rustynes-dap --no-default-features --all-targets -- -D warnings
gate clippy-harness-traces cargo clippy -p rustynes-test-harness --all-targets --features cpu-boot-trace,irq-timing-trace,ppu-state-trace -- -D warnings
gate clippy-harness-phi2 cargo clippy -p rustynes-test-harness --all-targets --features test-roms,phi2-write-sweep -- -D warnings
gate clippy-ppu-phi2-pst cargo clippy -p rustynes-ppu --all-targets --features ppu-state-trace,phi2-write-sweep -- -D warnings
gate clippy-frontend-scripting cargo clippy -p rustynes-frontend --all-targets --features scripting -- -D warnings
gate clippy-frontend-scripting-hdpack cargo clippy -p rustynes-frontend --all-targets --features scripting,hd-pack -- -D warnings
gate clippy-frontend-ra cargo clippy -p rustynes-frontend --all-targets --features retroachievements -- -D warnings
gate clippy-frontend-no-race-online cargo clippy -p rustynes-frontend --all-targets --no-default-features --features wasm-winit,emu-thread,help-tui,gpu-timing -- -D warnings
gate clippy-frontend-full cargo clippy -p rustynes-frontend --all-targets --features full -- -D warnings
gate clippy-mappers-noaudio cargo clippy -p rustynes-mappers --no-default-features --all-targets -- -D warnings
gate clippy-harness-commercial cargo clippy -p rustynes-test-harness --all-targets --features commercial-roms,debug-hooks -- -D warnings
gate clippy-harness-roms cargo clippy -p rustynes-test-harness --all-targets --features test-roms,commercial-roms -- -D warnings
gate clippy-wasm cargo clippy -p rustynes-frontend --target wasm32-unknown-unknown --lib --bins -- -D warnings
gate clippy-wasm-canvas cargo clippy -p rustynes-frontend --target wasm32-unknown-unknown --no-default-features --features wasm-canvas --lib --bins -- -D warnings
gate clippy-wasm-browser-cheevos cargo clippy -p rustynes-frontend --target wasm32-unknown-unknown --features browser-cheevos --lib --bins -- -D warnings
gate build-tests-32-bit cargo build --tests -p rustynes-core --target wasm32-unknown-unknown
gate clippy-netplay-signaling cargo clippy -p rustynes-netplay --all-targets --features signaling-server -- -D warnings
gate rustdoc env RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
gate rustdoc-cosim env RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --manifest-path "$cosim"
# The fuzz targets run on nightly (CI's `fuzz` job), but they compile on the pinned
# toolchain, and a changed signature breaks them there first (v3.8.2).
gate check-fuzz cargo check --manifest-path fuzz/Cargo.toml
gate wasm-core-bench env "WASM_BENCH_DIR=$log_dir/wasm-core-bench" bash scripts/perf/wasm_core_bench/check.sh
gate no-std cargo build -p rustynes-core --target thumbv7em-none-eabihf --no-default-features
# The iOS FFI is `#[cfg(target_os = "ios")]`, so no cargo invocation above
# compiles it; this script type-checks it on the host against a stub renderer.
# Added after v3.2.0's first CI run, where it was the one gate this list
# lacked, and the one that failed (ffi.rs had moved to a zero-copy render).
gate ios-host-typecheck scripts/ios-host-typecheck.sh
gate deny cargo deny check
gate deny-cosim cargo deny --manifest-path "$cosim" check
gate deny-fuzz cargo deny --manifest-path fuzz/Cargo.toml check advisories bans sources
gate test-workspace cargo test --workspace
gate test-cosim cargo test --manifest-path "$cosim"
gate test-cosim-ppu-trace cargo test --manifest-path "$cosim" --features ppu-state-trace
gate test-dap-no-lua cargo test -p rustynes-dap --no-default-features --test no_lua
gate test-core-profiler cargo test -p rustynes-core --features guest-profiler --test guest_profiler
gate test-servers-profiler cargo test -p rustynes-mcp -p rustynes-dap --features rustynes-mcp/guest-profiler,rustynes-dap/guest-profiler
gate test-mappers-noaudio cargo test -p rustynes-mappers --no-default-features
# Without the setting the test passes on a machine that cannot draw. Mesa's lavapipe will do.
gate test-frame-colours env RUSTYNES_REQUIRE_GPU=1 cargo test -p rustynes-gfx-shaders --features frame-texture --test frame_colours
gate test-netplay-signaling cargo test -p rustynes-netplay --features signaling-server --test signaling_limits
gate test-frontend-full cargo test -p rustynes-frontend --lib --features full
gate test-core-features cargo test -p rustynes-core --features debug-hooks,hd-pack
gate test-ppu-features cargo test -p rustynes-ppu --features debug-hooks,hd-pack
gate test-apu-features cargo test -p rustynes-apu --features debug-hooks
gate test-script-features cargo test -p rustynes-script --features script-ipc,script-sqlite
if [ $roms -eq 1 ]; then
  # Release, and the two packages that have the feature, as ci.yml's test-roms job.
  gate test-roms cargo test --release -p rustynes-test-harness -p rustynes-mappers --features rustynes-test-harness/test-roms,rustynes-mappers/test-roms
  if [ -d tests/roms/external ] && [ -n "$(ls -A tests/roms/external 2>/dev/null)" ]; then
    gate test-roms-commercial cargo test --workspace --features test-roms,commercial-roms
  else
    skip test-roms-commercial "no dumps staged under tests/roms/external/"
  fi
else
  skip test-roms "--no-roms"
  skip test-roms-commercial "--no-roms"
fi

if [ $ran -eq 0 ]; then
  echo "run_gates.sh: no gate matched '--only $only'" >&2
  exit 2
fi
echo "$ran gates ran, $failed failed"
[ $failed -eq 0 ]
