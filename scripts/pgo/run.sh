#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Provenance: attributed on uncertainty to Mesen2 (GPL-3.0-or-later): the recipe, "adapted from Mesen2's `buildPGO.sh`/`PGOHelper`" (maintainer's decision, 2026-12-19, ADR 0055).
# See docs/originality-and-provenance.md (Section 1) and NOTICE.

# v2.8.0 Phase 4 — profile-guided-optimization recipe for the shipping
# `rustynes` binary, adapted from Mesen2's `buildPGO.sh`/`PGOHelper`
# (instrument -> train on a ROM sweep at maximum speed -> merge -> rebuild).
#
# Prerequisites (one-time):
#   cargo install cargo-pgo
#   rustup component add llvm-tools-preview
#
# Training corpus: the committed CC0/MIT test ROMs always work; drop your
# own game dumps (never committed) into tests/roms/external/PGOGames/ for a
# more representative profile (varied mappers + heavy scrollers recommended:
# NROM / MMC1 / MMC3 / MMC5 / VRC6 titles).
#
# Usage:  scripts/pgo/run.sh [frames-per-rom]
#   The optimized binary lands at target/<triple>/release/rustynes.
#   Compare against the plain release build with
#   `cargo bench -p rustynes-core --bench full_frame` or a frame-time soak.
set -euo pipefail
cd "$(dirname "$0")/../.."

FRAMES="${1:-3600}" # ~60 s of NTSC gameplay per ROM at full speed
# v2.9.7 — the shipping binary is the `full` build (release.yml), so the
# PGO-optimized frontend is too; otherwise a promoted PGO Linux asset would
# silently drop RetroAchievements, Lua, HD packs and A/V recording. Override
# with PGO_FEATURES="" for a default-feature build.
FEATURES="${PGO_FEATURES-full}"

command -v cargo-pgo >/dev/null || {
    echo "error: cargo-pgo not installed (cargo install cargo-pgo)" >&2
    exit 1
}

echo "== 1/3 instrumented build (trainer + shared core crates) =="
cargo pgo build -- -p rustynes-test-harness --bin pgo_trainer

echo "== 2/3 training run (${FRAMES} frames per ROM, scripted input) =="
TRIPLE="$(rustc -vV | sed -n 's/host: //p')"
"target/${TRIPLE}/release/pgo_trainer" "${FRAMES}"

echo "== 3/3 optimized build of the shipping frontend =="
cargo pgo optimize build -- -p rustynes-frontend --features "${FEATURES}"

echo "done: target/${TRIPLE}/release/rustynes (PGO-optimized)"
echo "Optional extra: 'cargo pgo bolt build -- -p rustynes-frontend --features full' chains BOLT"
echo "post-link optimization on Linux (the CI promotion bar is >3%; see"
echo ".github/workflows/pgo.yml + docs/performance.md)."
