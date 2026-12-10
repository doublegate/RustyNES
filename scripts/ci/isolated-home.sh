#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Run a command (a test step) with HOME and the XDG base directories pointed
# at a throwaway directory under $RUNNER_TEMP, so no test can read or write a
# real home directory's RustyNES config or data.
#
#   bash scripts/ci/isolated-home.sh cargo test --workspace
#
# Why (v3.7.2, PR #695 round 2): a frontend unit test drove `App::load_rom_at`,
# whose Recent-ROMs update saved the config to `Config::default_path()`, and
# overwrote a developer's real `~/.config/rustynes/config.toml`. The code now
# refuses that under `cfg(test)`, but on a self-hosted runner the runner's own
# home is the only other thing between a test and a real user's files, so the
# test steps also run with a scratch home. GitHub-hosted runners are throwaway
# machines; this is cheap there and essential on a self-hosted one.
#
# Cargo and rustup are pinned to the REAL home's toolchain first: both default
# to `$HOME/.cargo` / `$HOME/.rustup`, and moving HOME alone would leave the
# step without a toolchain (or with a cold registry). The scratch home is only
# for what the code under test resolves through `directories` / XDG.
#
# Scope:
#   * RUSTYNES_CONFIG_DIR / RUSTYNES_DATA_DIR are honoured by the frontend's
#     `Config::default_path()` / `Config::default_data_dir()` on EVERY
#     platform, so they isolate integration tests, doc-tests and Windows too,
#     where the `cfg(test)` refusals do not apply (integration tests and
#     doc-tests compile the library without `cfg(test)`) or `directories`
#     ignores HOME (Windows asks the known-folder API).
#   * HOME / XDG_* / APPDATA / LOCALAPPDATA are moved as well, for anything
#     else that resolves a home directory.
#   * Every invocation gets its own fresh directory (`mktemp -d`), so two
#     steps of one job never share state.
#
# Run it with `bash`, not as `./scripts/...`: the executable bit does not
# survive this repository's `core.fileMode=false` checkouts (see #667).
set -euo pipefail

if [ "$#" -eq 0 ]; then
  echo "usage: bash scripts/ci/isolated-home.sh <command> [args...]" >&2
  exit 2
fi

: "${RUNNER_TEMP:?RUNNER_TEMP is unset: this wrapper is for GitHub Actions steps}"

# Keep the toolchain where it is before HOME moves.
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"

scratch="$(mktemp -d "$RUNNER_TEMP/rustynes-test-home.XXXXXX")"
mkdir -p "$scratch/.config" "$scratch/.local/share" "$scratch/.cache" \
  "$scratch/AppData/Roaming" "$scratch/AppData/Local" \
  "$scratch/rustynes-config" "$scratch/rustynes-data"

export HOME="$scratch"
export XDG_CONFIG_HOME="$scratch/.config"
export XDG_DATA_HOME="$scratch/.local/share"
export XDG_CACHE_HOME="$scratch/.cache"
export APPDATA="$scratch/AppData/Roaming"
export LOCALAPPDATA="$scratch/AppData/Local"
export RUSTYNES_CONFIG_DIR="$scratch/rustynes-config"
export RUSTYNES_DATA_DIR="$scratch/rustynes-data"

echo "isolated-home: HOME=$HOME (CARGO_HOME=$CARGO_HOME, RUSTUP_HOME=$RUSTUP_HOME)" >&2
exec "$@"
