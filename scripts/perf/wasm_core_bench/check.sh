#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The core's wasm benchmark builds against this tree and runs under node: the same module
# twice, whose hashes must agree, and a hash for each of two ROMs. Without wasm-opt, and
# no time is judged. For ci.yml and run_gates.sh, so that both do the same (v3.8.4: the
# local gate only built it).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.."
here=scripts/perf/wasm_core_bench
export WASM_BENCH_DIR="${WASM_BENCH_DIR:-$PWD/target/wasm-core-bench}" WASM_OPT=none
bash "$here/build.sh" . ci debug-hooks
module="$WASM_BENCH_DIR/out/ci-raw.wasm"
node "$here/run.mjs" tests/roms/ghost/ghost_demo.nes 60 2 "$module" "$module"
node "$here/hashlist.mjs" "$module" 60 tests/roms/ghost/ghost_demo.nes tests/roms/nestest/nestest.nes
