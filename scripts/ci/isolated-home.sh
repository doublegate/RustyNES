#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Run a command (a test step) with HOME and the XDG base directories pointed
# at a throwaway directory under $RUNNER_TEMP, so no test can read or write a
# real home directory's RustyNES config or data.
#
#   bash scripts/ci/isolated-home.sh cargo test --workspace
#
# Why (v3.7.2): a frontend unit test that drives `App::load_rom_at` reaches a
# Recent-ROMs config save, and with nothing in the way that save overwrites a
# real `~/.config/rustynes/config.toml`. The code refuses that under
# `cfg(test)`, but on a self-hosted runner the runner's own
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

# Keep the toolchain where it is before HOME moves. `${HOME:-}`: under
# `set -u` an unset HOME must not abort the step; with neither HOME nor
# CARGO_HOME / RUSTUP_HOME set, cargo and rustup keep their own defaults.
if [ -z "${CARGO_HOME:-}" ] && [ -n "${HOME:-}" ]; then
  export CARGO_HOME="$HOME/.cargo"
fi
if [ -z "${RUSTUP_HOME:-}" ] && [ -n "${HOME:-}" ]; then
  export RUSTUP_HOME="$HOME/.rustup"
fi
# On Windows (Git Bash) `$HOME` is an MSYS path (/c/Users/...), which MSYS
# translates only for arguments and the variables it knows, never for
# CARGO_HOME / RUSTUP_HOME: native cargo.exe and rustup.exe would be handed a
# path they cannot open. Hand them the mixed form (C:/Users/...), as `scratch`
# below. Not latent: on `windows-latest` the toolchain action exports a native
# CARGO_HOME, but RUSTUP_HOME is unset, and this script derived
# RUSTUP_HOME=/c/Users/runneradmin/.rustup (run 48810413983, job
# 150091923383, `test (windows-latest)`). That job passed anyway; how rustup
# resolved the MSYS path was not traced. `cygpath -m` of a path already in
# native or mixed form returns it in mixed form, which both accept.
if command -v cygpath >/dev/null 2>&1; then
  if [ -n "${CARGO_HOME:-}" ]; then
    CARGO_HOME="$(cygpath -m -- "$CARGO_HOME")"
    export CARGO_HOME
  fi
  if [ -n "${RUSTUP_HOME:-}" ]; then
    RUSTUP_HOME="$(cygpath -m -- "$RUSTUP_HOME")"
    export RUSTUP_HOME
  fi
fi

scratch="$(mktemp -d "$RUNNER_TEMP/rustynes-test-home.XXXXXX")"
# On Windows (Git Bash) hand native programs a mixed-form path (C:/...), which
# both they and bash accept, rather than the /c/... form mktemp returns.
if command -v cygpath >/dev/null 2>&1; then
  scratch="$(cygpath -m "$scratch")"
fi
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

echo "isolated-home: HOME=$HOME (CARGO_HOME=${CARGO_HOME:-default}, RUSTUP_HOME=${RUSTUP_HOME:-default})" >&2
exec "$@"
