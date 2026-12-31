#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Trunk downloads wasm-bindgen and wasm-opt by itself, at the versions that Trunk.toml
# pins, and checks neither: what a release page holds that day writes the page we publish
# (v3.8.4). This puts both, checked, where trunk looks before it downloads.
#
#   install-trunk-tools.sh          before `trunk build` (Linux x86-64)
#   install-trunk-tools.sh --used   after it: trunk's folder still holds these two only,
#                                   unchanged, so it fetched nothing
#
# A new version in Trunk.toml needs the checksum of its archive here.
set -euo pipefail

declare -A SHA256=(
  [wasm-bindgen-0.2.132-x86_64-unknown-linux-musl]=b541dbefbab6f8aa68dd86bc0f52a3877bd5ef042bc851639616536ead9bc630
  [binaryen-version_134.a-x86_64-linux]=1d36402f83ccef82f7d53ed5cc4a1f55b73b4e9e141e469397cdcdc33d46f6dd
)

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
  sed -n "s/^$1 = \"\\([^\"]*\\)\"\$/\\1/p" "$root/crates/rustynes-frontend/web/Trunk.toml"
}

# install NAME URL TOP DESTINATION FILE...: the files of the archive's folder TOP.
install() {
  local name="$1" url="$2" top="$3" to="$cache/$4" archive="$RUNNER_TEMP/$1.tar.gz"
  shift 4
  [[ -n "${SHA256[$name]:-}" ]] || { echo "::error::no checksum for $name"; exit 1; }
  curl -fsSL --retry 3 -o "$archive" "$url"
  echo "${SHA256[$name]}  $archive" | sha256sum -c -
  mkdir -p "$to"
  tar -xzf "$archive" -C "$to" --strip-components=1 "${@/#/$top/}"
}

[[ ! -e "$cache" && ! -L "$cache" ]] || { echo "::error::$cache is there already"; exit 1; }
v="$(pinned wasm_bindgen)"
name="wasm-bindgen-$v-x86_64-unknown-linux-musl"
install "$name" "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/$v/$name.tar.gz" \
  "$name" "wasm-bindgen-$v" wasm-bindgen
v="$(pinned wasm_opt)"
name="binaryen-$v-x86_64-linux"
install "$name" "https://github.com/WebAssembly/binaryen/releases/download/$v/$name.tar.gz" \
  "binaryen-$v" "wasm-opt-$v" bin/wasm-opt
sums > "$record"
cat "$record"
