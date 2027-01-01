#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Trunk downloads wasm-bindgen and wasm-opt by itself, at the versions that Trunk.toml
# pins, and checks neither: what a release page holds that day writes the page we publish
# (v3.8.4). web.yml downloads and checks both; this puts them where trunk looks first.
#
#   install-trunk-tools.sh          before `trunk build` (Linux x86-64): unpacks
#                                   $RUNNER_TEMP/wasm-bindgen.tar.gz and binaryen.tar.gz
#   install-trunk-tools.sh --used   after it: trunk's folder still holds these two only,
#                                   unchanged, so it fetched nothing
#
# A new version in Trunk.toml needs its version and its checksum in web.yml.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cache="${XDG_CACHE_HOME:-$HOME/.cache}/trunk"
record="${RUNNER_TEMP:?}/trunk-tools.sha256"

# Everything in the folder that is no folder: a link counts by what it points to, and one
# that points nowhere fails.
sums() {
  (cd "$cache" && find . ! -type d -print0 | sort -z | xargs -0 sha256sum)
}

if [[ $# -eq 1 && "$1" == --used ]]; then
  sums | diff "$record" - || {
    echo "::error::trunk fetched or changed a tool: see the difference above"
    exit 1
  }
  echo "trunk used the two checked tools and fetched none"
  exit 0
fi
[[ $# -eq 0 ]] || { echo "usage: install-trunk-tools.sh [--used]" >&2; exit 2; }

pinned() {
  local v
  v="$(sed -n "s/^$1 = \"\\([^\"]*\\)\"\$/\\1/p" "$root/crates/rustynes-frontend/web/Trunk.toml")"
  [[ -n "$v" ]] || { echo "::error::Trunk.toml has no line \`$1 = \"...\"\`" >&2; return 1; }
  echo "$v"
}

# unpack ARCHIVE TOP DESTINATION FILE: one file of the archive's folder TOP.
unpack() {
  mkdir -p "$cache/$3"
  tar -xzf "$RUNNER_TEMP/$1.tar.gz" -C "$cache/$3" --strip-components=1 "$2/$4"
}

[[ ! -e "$cache" && ! -L "$cache" ]] || { echo "::error::$cache is there already"; exit 1; }
v="$(pinned wasm_bindgen)"
unpack wasm-bindgen "wasm-bindgen-$v-x86_64-unknown-linux-musl" "wasm-bindgen-$v" wasm-bindgen
v="$(pinned wasm_opt)"
unpack binaryen "binaryen-$v" "wasm-opt-$v" bin/wasm-opt
sums > "$record"
cat "$record"
