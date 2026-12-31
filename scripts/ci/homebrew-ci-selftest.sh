#!/usr/bin/env bash
# Self-test of the homebrew CI action's script
# (.github/actions/homebrew-ci/run.sh): what it refuses, what it passes on, and
# what it returns. Uses a stand-in for the `rustynes` binary that records its
# arguments, so it needs no build. Pass a real binary to also run the action's
# two commands on a committed test ROM:
#
#   scripts/ci/homebrew-ci-selftest.sh [path/to/rustynes]
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
run_sh=$here/.github/actions/homebrew-ci/run.sh
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
work=$tmp/work
mkdir -p "$work/build"
printf 'rom' >"$work/build/my game.nes"
printf 'lua' >"$work/check.lua"
printf '{}' >"$work/golden.json"
printf 'secret' >"$tmp/outside.nes"
ln -s "$tmp/outside.nes" "$work/link.nes"

# The stand-in prints each argument on a line of its own in brackets, and exits
# with STUB_<command> (test-rom -> STUB_TEST, hazards -> STUB_HAZARDS).
cat >"$tmp/rustynes" <<'STUB'
#!/usr/bin/env bash
printf '[%s]' "$@" >>"$STUB_LOG"
printf '\n' >>"$STUB_LOG"
echo "::error::from the script"
case $1 in
  test-rom) exit "${STUB_TEST:-0}" ;;
  hazards)
    while (($#)); do
      [[ $1 != --json-out ]] || printf '{}' >"$2"
      shift
    done
    exit "${STUB_HAZARDS:-0}"
    ;;
esac
STUB
chmod +x "$tmp/rustynes"

failures=0
# expect NAME STATUS TEXT COMMAND [VAR=VALUE...]: run.sh COMMAND in a clean
# environment must exit STATUS and print (or log) TEXT.
expect() {
  local name=$1 want=$2 text=$3 command=$4 got=0 out
  shift 4
  : >"$tmp/log"
  out=$(env -i PATH="$PATH" GITHUB_WORKSPACE="$work" BUILT="$tmp/rustynes" \
    STUB_LOG="$tmp/log" "$@" bash "$run_sh" "$command" 2>&1) || got=$?
  if [[ $got != "$want" || $out$(cat "$tmp/log") != *"$text"* ]]; then
    echo "FAIL $name: exit $got, wanted $want and \"$text\""
    printf '%s\n' "$out" | sed 's/^/    /'
    sed 's/^/    log: /' "$tmp/log"
    failures=$((failures + 1))
  else
    echo "ok   $name"
  fi
}

rom=INPUT_ROM="build/my game.nes"

# The program that is tested is the one that was built: not one that the caller's settings
# name, nor an older one where cargo usually puts it.
mkdir "$tmp/stub"
cat >"$tmp/stub/cargo" <<'STUB'
#!/usr/bin/env bash
[[ " $* " == *" --locked "* && " $* " == *" --message-format=json"* ]] || exit 2
echo '{"reason":"compiler-artifact","target":{"name":"rustynes","kind":["lib"]},"executable":null,"fresh":false}'
# Another program of the same build, after ours, is not the one.
[[ -z ${STUB_BINARY:-} ]] ||
  echo '{"reason":"compiler-artifact","target":{"name":"rustynes","kind":["bin"]},"executable":"'"${STUB_BINARY//\\/\\\\}"'","fresh":false}'
echo '{"reason":"compiler-artifact","target":{"name":"other","kind":["bin"]},"executable":"/bin/false","fresh":false}'
echo '{"reason":"build-finished","success":true}'
STUB
chmod +x "$tmp/stub/cargo"
: >"$tmp/output"
expect "the build says where the program is" 0 "built $tmp/rustynes" build \
  PATH="$tmp/stub:$PATH" GITHUB_OUTPUT="$tmp/output" STUB_BINARY="$tmp/rustynes" RUSTYNES_BIN=/bin/false
ln -s rustynes "$tmp/a\\b"
expect "a path that JSON writes another way" 0 "built $tmp/a\\b" build \
  PATH="$tmp/stub:$PATH" GITHUB_OUTPUT=/dev/null STUB_BINARY="$tmp/a\\b"
expect "a folder is no program" 1 "named no program" build \
  PATH="$tmp/stub:$PATH" GITHUB_OUTPUT=/dev/null STUB_BINARY="$tmp"
expect "nor is a folder tested" 1 "no program was built" test "$rom" BUILT="$tmp"
expect "a build without a program" 1 "named no program" build \
  PATH="$tmp/stub:$PATH" GITHUB_OUTPUT=/dev/null
[[ $(cat "$tmp/output") == "binary=$tmp/rustynes" ]] || {
  echo "FAIL the build's output: $(cat "$tmp/output")"
  failures=$((failures + 1))
}
expect "no other program is run" 0 "[hazards]" test "$rom" RUSTYNES_BIN=/bin/false
expect "nothing built, nothing tested" 1 "no program was built" test "$rom" BUILT=

# Refusals.
mkdir "$tmp/mac" && printf '#!/bin/sh\necho Darwin\n' >"$tmp/mac/uname"
chmod +x "$tmp/mac/uname"
for command in check build test; do
  expect "a runner that is not Linux ($command)" 1 "runs on Linux runners" \
    "$command" "$rom" PATH="$tmp/mac:$PATH"
done
expect "no rom" 1 "rom is required" check
expect "missing rom" 1 "rom: no such file" check INPUT_ROM=nope.nes
expect "absolute path" 1 "must be relative" check INPUT_ROM="$tmp/outside.nes"
expect "path that climbs out" 1 "leaves the workspace" check INPUT_ROM=../outside.nes
expect "symlink that leads out" 1 "leaves the workspace" check INPUT_ROM=link.nes
expect "line break" 1 "contains a line break" check INPUT_ROM=$'a\n::warning::x'
expect "output that climbs out" 1 "output contains '..'" check "$rom" INPUT_OUTPUT=../out
expect "frames not a number" 1 "frames must be" check "$rom" INPUT_FRAMES='1; id'
expect "frames zero" 1 "frames must be" check "$rom" INPUT_FRAMES=0
expect "frames too many" 1 "frames must be" check "$rom" INPUT_FRAMES=216001
expect "frames octal" 1 "frames must be" check "$rom" INPUT_FRAMES=010
expect "hazard-frames too many" 1 "hazard-frames must be" check "$rom" INPUT_HAZARD_FRAMES=36001
expect "epoch an option" 1 "epoch must be" check "$rom" INPUT_EPOCH=--bless
expect "hazards unknown" 1 "hazards must be" check "$rom" INPUT_HAZARDS=maybe
expect "nothing to check" 1 "nothing to check" check "$rom" INPUT_HAZARDS=off

# What is passed on, each value one argument.
expect "defaults run the hazard finder" 0 "[hazards][$work/build/my game.nes]" test "$rom"
expect "everything is passed on" 0 \
  "[test-rom][$work/build/my game.nes][--frames][60][--epoch][12][--script][$work/check.lua][--golden][$work/golden.json][--out][$work/out]" \
  test "$rom" INPUT_FRAMES=60 INPUT_EPOCH=12 INPUT_SCRIPT=check.lua INPUT_GOLDEN=golden.json \
  INPUT_OUTPUT=out INPUT_HAZARDS=off
printf 'rom' >"$work/\$(touch pwned).nes"
# shellcheck disable=SC2016 # the point is that nothing expands it
expect "a command substitution stays text" 0 '$(touch pwned).nes]' test 'INPUT_ROM=$(touch pwned).nes'
if [[ -e pwned || -e $work/pwned ]]; then
  echo "FAIL a value was run as a command"
  failures=$((failures + 1))
fi
printf 'rom' >"$work/--bless"
expect "a name like an option stays a path" 0 "[hazards][$work/--bless]" test INPUT_ROM=--bless

# What it returns.
expect "a failed check" 4 "failed a check" test "$rom" INPUT_SCRIPT=check.lua STUB_TEST=4
expect "another epoch" 6 "another emulation epoch" test "$rom" INPUT_GOLDEN=golden.json STUB_TEST=6
expect "both run when the first fails" 4 "[hazards]" test "$rom" INPUT_SCRIPT=check.lua STUB_TEST=4
expect "an error is not hidden by a failed check" 1 "hazards could not run" \
  test "$rom" INPUT_SCRIPT=check.lua STUB_TEST=4 STUB_HAZARDS=1
expect "nor by a hazard" 1 "test-rom could not run" \
  test "$rom" INPUT_SCRIPT=check.lua STUB_TEST=1 STUB_HAZARDS=4
mkdir "$work/newline" && : >"$work/newline/"$'\n'
expect "an output that holds a file named by a line break" 1 "new or empty directory" \
  check "$rom" INPUT_OUTPUT=newline
expect "a hazard fails by default" 4 "::error title=RustyNES::the ROM depends" test "$rom" STUB_HAZARDS=4
expect "a hazard can be a warning" 0 "::warning title=RustyNES::the ROM depends" \
  test "$rom" STUB_HAZARDS=4 INPUT_HAZARDS=warn
expect "a report that cannot be written" 1 "hazards could not run" \
  test "$rom" STUB_HAZARDS=1 INPUT_OUTPUT=unwritten
expect "a killed analysis" 137 "hazards could not run" test "$rom" STUB_HAZARDS=137
expect "another epoch, hazards only" 6 "another emulation epoch" \
  test "$rom" INPUT_EPOCH=13 STUB_HAZARDS=6
expect "the epoch reaches the hazard finder" 0 "my game.nes][--epoch][14]" \
  test "$rom" INPUT_EPOCH=14
expect "a warning does not hide an error" 1 "hazards could not run" \
  test "$rom" STUB_HAZARDS=1 INPUT_HAZARDS=warn

# Links planted in the checkout where the output goes. The stand-in writes
# nothing, so what could reach the victim is the script's own report.
# untouched NAME: the victim and the directory beside it are as they were.
untouched() {
  if [[ $(cat "$tmp/victim") != untouched || -n $(find "$tmp/elsewhere" "$work/inside" -mindepth 1) ]]; then
    echo "FAIL $1: something was written through a link"
    printf 'untouched' >"$tmp/victim"
    find "$tmp/elsewhere" "$work/inside" -mindepth 1 -delete
    failures=$((failures + 1))
  fi
}
printf 'untouched' >"$tmp/victim"
mkdir "$tmp/elsewhere" "$work/inside" "$work/planted"
ln -s "$tmp/victim" "$work/planted/hazards.json"
expect "a planted report" 1 "output must be a new or empty directory" \
  test "$rom" INPUT_OUTPUT=planted
untouched "a planted report"
ln -s "$tmp/elsewhere" "$work/link-out"
expect "an output link that leads out" 1 "output" test "$rom" INPUT_OUTPUT=link-out
untouched "an output link that leads out"
ln -s inside "$work/link-in"
for path in link-in link-in/ link-in/sub; do
  expect "an output link inside ($path)" 1 "output goes through a symbolic link" \
    test "$rom" INPUT_OUTPUT="$path"
  untouched "an output link inside ($path)"
done
expect "an output that climbs and returns" 1 "output contains '..'" \
  test "$rom" INPUT_OUTPUT=build/../fresh
expect "an output that climbs through a link" 1 "output contains '..'" \
  test "$rom" INPUT_OUTPUT=link-in/../fresh
expect "an output that is a file" 1 "output must be a new or empty directory" \
  test "$rom" INPUT_OUTPUT=check.lua
# Refused by `check`, before anything is built.
for path in check.lua/sub check.lua/a/b; do
  expect "an output under a file ($path)" 1 "output must be a new or empty directory" \
    check "$rom" INPUT_OUTPUT="$path"
done
expect "the workspace as output" 1 "output leaves the workspace" test "$rom" INPUT_OUTPUT=.
for path in new1/ ./new2 new3/a/b; do
  expect "a new output ($path)" 0 "[--json-out]" test "$rom" INPUT_OUTPUT="$path"
  [[ -f $work/$path/hazards.json ]] || {
    echo "FAIL no report in $path"
    failures=$((failures + 1))
  }
done
ln -s missing "$work/dangling"
expect "a dangling output link" 1 "output goes through a symbolic link" \
  test "$rom" INPUT_OUTPUT=dangling
mkdir "$work/empty"
expect "an empty output directory" 0 "[--json-out][$work/empty/hazards.json]" test "$rom" INPUT_OUTPUT=empty
[[ -f $work/empty/hazards.json ]] || {
  echo "FAIL no report in an empty output directory"
  failures=$((failures + 1))
}

# The program's output is bracketed by stop-commands with one random token.
out=$(env -i PATH="$PATH" GITHUB_WORKSPACE="$work" BUILT="$tmp/rustynes" \
  STUB_LOG="$tmp/log" "$rom" bash "$run_sh" test)
token=$(sed -n 's/^::stop-commands::\([0-9a-f]\{32\}\)$/\1/p' <<<"$out")
if [[ -n $token && $out == *"::stop-commands::$token"*"::error::from the script"*"::$token::"* ]]; then
  echo "ok   the program cannot issue workflow commands"
else
  echo "FAIL the program's output is not bracketed"
  failures=$((failures + 1))
fi

# With a real binary: the clean ROM passes, the one with a hazard fails.
if [[ -n ${1:-} ]]; then
  real=$(realpath -- "$1")
  cp "$here/tests/roms/hazards/clean.nes" "$here/tests/roms/hazards/uninit_ram.nes" "$work/"
  cat >"$work/real.lua" <<'LUA'
emu.onFrame(function()
  assert(emu.read(0x11) <= 60, "the NMI handler counts frames")
end)
LUA
  expect "real: a clean ROM passes" 0 "PASS: 60 frames" test BUILT="$real" \
    INPUT_ROM=clean.nes INPUT_SCRIPT=real.lua INPUT_FRAMES=60 INPUT_HAZARD_FRAMES=20 INPUT_OUTPUT=o
  grep -q '"hazards": \[\]' "$work/o/hazards.json" || {
    echo "FAIL no JSON report"
    failures=$((failures + 1))
  }
  # The program's own rule, from the workspace as a pull request left it.
  ln -s "$tmp/elsewhere" "$work/real-link"
  for path in real-link real-link/ real-link/sub link-in/ dangling; do
    got=0
    (cd "$work" && "$real" test-rom clean.nes --script real.lua --frames 5 --out "$path") \
      >/dev/null 2>&1 || got=$?
    [[ $got == 1 ]] || {
      echo "FAIL real: --out $path: exit $got"
      failures=$((failures + 1))
    }
    untouched "real: --out $path"
  done
  for path in real-link/r.json link-in/r.json dangling real-link; do
    got=0
    (cd "$work" && "$real" hazards clean.nes --frames 5 --seeds 1 --json-out "$path") \
      >/dev/null 2>&1 || got=$?
    [[ $got == 1 ]] || {
      echo "FAIL real: --json-out $path: exit $got"
      failures=$((failures + 1))
    }
    untouched "real: --json-out $path"
  done
  expect "real: a hazard fails" 4 "uninitialised RAM: HAZARD" test BUILT="$real" \
    INPUT_ROM=uninit_ram.nes INPUT_HAZARD_FRAMES=20
fi

if ((failures)); then
  echo "$failures failed"
  exit 1
fi
echo "homebrew-ci self-test passed"
