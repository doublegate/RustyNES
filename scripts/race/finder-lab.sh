#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Measure "Find my character" on your own games (scripts/race/README.md).
#
#   finder-lab.sh record <list> <recordings> [seed]     play each game of a list once
#   finder-lab.sh find   <recordings> <out>             search every recording
#   finder-lab.sh apply  <found> <recordings> <out>     rules of one set on another
#   finder-lab.sh race   <list> <found> <out>           a real race with each rule
#
# <list> is a file of your own with one ROM path a line. Recordings and results are
# named after the line, so the games' names are in none of them; keep the list, the
# recordings and the pictures out of the repository all the same.
#
# LAB_JOBS (default 2) games at once: recording uses up to four threads for each.
set -euo pipefail

usage() {
  sed -n '3,17p' "$0" | cut -c3-
  exit 2
}

root=$(cd "$(dirname "$0")/../.." && pwd)
jobs_at_once=${LAB_JOBS:-2}

[ "$#" -ge 3 ] || usage
command=$1
shift

# Optimised, but without the whole-program pass of a release: that takes minutes.
CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
  cargo build --quiet --release --manifest-path "$root/Cargo.toml" \
  -p rustynes-frontend --example finder_lab
lab=${CARGO_TARGET_DIR:-$root/target}/release/examples/finder_lab

# Run the lab for item $1 and keep its last line in <out>/$1.txt.
one() {
  local n=$1 out=$2 said
  shift 2
  said=$("$lab" "$@" 2>&1 | tail -n 1) || true
  echo "$n $said" >"$out/$n.txt"
}

gate() {
  while [ "$(jobs -rp | wc -l)" -ge "$jobs_at_once" ]; do wait -n || true; done
}

results() {
  wait
  cat "$1"/[0-9]*.txt | tee "$1/results.txt"
}

case $command in
  record)
    list=$1 out=$2 seed=${3:-1} i=0
    mkdir -p "$out"
    while IFS= read -r rom; do
      i=$((i + 1))
      n=$(printf '%03d' "$i")
      if [ -z "$rom" ] || [ -s "$out/$n.rec" ]; then continue; fi
      one "$n" "$out" record "$rom" "$out/$n.rec" "$seed" &
      gate
    done <"$list"
    results "$out"
    ;;
  find)
    out=$2
    mkdir -p "$out"
    for rec in "$1"/*.rec; do
      n=$(basename "$rec" .rec)
      one "$n" "$out" find "$rec" "$out/$n" &
      gate
    done
    results "$out"
    ;;
  apply)
    [ "$#" -eq 3 ] || usage
    out=$3
    mkdir -p "$out"
    for map in "$1"/*.toml; do
      n=$(basename "$map" .toml)
      if [ ! -s "$2/$n.rec" ]; then continue; fi
      one "$n" "$out" apply "$map" "$2/$n.rec" "$out/$n" &
      gate
    done
    results "$out"
    ;;
  race)
    [ "$#" -eq 3 ] || usage
    out=$3 i=0
    mkdir -p "$out"
    while IFS= read -r rom; do
      i=$((i + 1))
      n=$(printf '%03d' "$i")
      if [ ! -s "$2/$n.toml" ]; then continue; fi
      one "$n" "$out" race "$rom" "$2/$n.toml" "$out/$n" &
      gate
    done <"$1"
    results "$out"
    ;;
  *) usage ;;
esac
