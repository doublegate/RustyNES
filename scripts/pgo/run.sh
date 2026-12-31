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
# Training corpus: seven committed test ROMs (tests/roms/LICENSES.md) always work; drop your
# own game dumps (never committed) into tests/roms/external/PGOGames/ for a
# more representative profile (varied mappers + heavy scrollers recommended:
# NROM / MMC1 / MMC3 / MMC5 / VRC6 titles).
#
# Usage:  scripts/pgo/run.sh [frames-per-rom]
#   Everything lands in pgo-out/: `rustynes` (the build to ship), and the training
#   program built plain and optimized (`trainer-plain`, `trainer-pgo`), which
#   scripts/pgo/gate.py compares.
set -euo pipefail
cd "$(dirname "$0")/../.."

FRAMES="${1:-3600}" # ~60 s of NTSC gameplay per ROM at full speed
# v2.9.7 — the shipping binary is the `full` build (release.yml), so the
# PGO-optimized frontend is too; otherwise a promoted PGO Linux asset would
# silently drop RetroAchievements, Lua, HD packs and A/V recording. Override
# with PGO_FEATURES="" for a default-feature build.
FEATURES="${PGO_FEATURES-full}"

# ONE selection of packages and features for every build below (v3.8.3). A profile is
# applied by symbol name. A symbol name holds a hash of how its crate was built, and
# cargo's part in that hash covers the features the whole selection turns on. Until
# v3.8.3 the training program was built by itself: its emulator had other features than
# the shipped one, so none of its functions had the name of a shipped function, and the
# "optimized" program had no profile for the emulator at all. rustc says so only when
# asked (`-pgo-warn-missing-function`); `gate.py profile` below asks.
#
# And ONE pair of programs. The hash also covers how a crate takes part in LTO, and the
# frontend's library, which is a shared library too (for the web), needs its dependencies
# in another form than the training program does. Asked for alone, with fat LTO, the
# training program had other names again (the first hosted run of v3.8.3: 0 of 3,157).
SELECT=(-p rustynes-test-harness -p rustynes-frontend)
if [ -n "${FEATURES}" ]; then
    ON="rustynes-frontend/${FEATURES//,/,rustynes-frontend/}"
    # The training program switches the HD record off as the frontend does, if it is built.
    [[ ",${FEATURES}," != *,full,* && ",${FEATURES}," != *,hd-pack,* ]] || ON+=",rustynes-test-harness/hd-pack"
    SELECT+=(--features "${ON}")
fi
SELECT+=(--bin pgo_trainer --bin rustynes)
TRIPLE="$(rustc -vV | sed -n 's/host: //p')"
# Where the caller's cargo builds elsewhere, the copies below would find nothing, or an old one.
export CARGO_TARGET_DIR="${PWD}/target"
BUILT="target/${TRIPLE}/release"
mkdir -p pgo-out

command -v cargo-pgo >/dev/null || {
    echo "error: cargo-pgo not installed (cargo install cargo-pgo)" >&2
    exit 1
}

echo "== 1/4 the training program, plain (what the result is compared with) =="
cargo build --release --target "${TRIPLE}" "${SELECT[@]}"
cp "${BUILT}/pgo_trainer" pgo-out/trainer-plain

echo "== 2/4 instrumented build =="
# It empties target/pgo-profiles first.
cargo pgo build -- "${SELECT[@]}"

echo "== 3/4 training run (${FRAMES} frames per ROM, scripted input) =="
"${BUILT}/pgo_trainer" "${FRAMES}"

echo "== 4/4 optimized build of the shipping frontend, and of the training program =="
cargo pgo optimize build -- "${SELECT[@]}"
cp "${BUILT}/pgo_trainer" pgo-out/trainer-pgo
cp "${BUILT}/rustynes" pgo-out/rustynes

echo "== did the profile reach the shipped program? =="
profdata="$(rustc --print sysroot)/lib/rustlib/${TRIPLE}/bin/llvm-profdata"
merged=""
while IFS= read -r file; do
    [[ -n "${merged}" && ! "${file}" -nt "${merged}" ]] || merged="${file}"
done < <(find target/pgo-profiles -name '*.profdata')
[[ -n "${merged}" ]] || { echo "error: no merged profile in target/pgo-profiles" >&2; exit 1; }
python3 scripts/pgo/gate.py profile --llvm-profdata "${profdata}" --profile "${merged}" \
    --binary pgo-out/rustynes

echo "done: pgo-out/rustynes. Judge it with scripts/pgo/gate.py (speed, same)."
