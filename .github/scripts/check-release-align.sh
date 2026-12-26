#!/usr/bin/env bash
# v3.7.5: guard the x86-64 release code alignment (docs/performance.md,
# "v3.7.5 release code alignment"). The flags live only in release.yml and
# pgo.yml, and neither workflow runs on a pull request, so without this check
# a toolchain bump that drops or renames either LLVM-internal option would
# pass CI and fail only when a release is cut, and the copies of the flag
# string could drift apart unnoticed. Checks:
#
#   1. release.yml sets CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS exactly
#      once and pgo.yml exactly twice (its `pgo` and `bolt` jobs), every copy
#      a double-quoted one-line string with at least one non-blank character,
#      all of them identical. So does ci.yml, once, for the relative frame-time
#      A/B (v3.8.2): it has to time the code as it ships, and unaligned builds
#      of two commits differ by where the linker put the same code.
#   2. None of the three mentions RUSTFLAGS, CARGO_ENCODED_RUSTFLAGS or
#      CARGO_BUILD_RUSTFLAGS outside a comment: as a YAML key, a shell
#      assignment, or a line written to GITHUB_ENV. Cargo prefers the first
#      two to every per-triple entry, so either would silently drop the
#      alignment. Deliberately conservative: it covers every job in all
#      of them, and an unrelated job that needs one must be reasoned about here.
#   3. pgo.yml installs cargo-pgo at least once, and every non-comment line
#      that installs it, in any argument order, pins exactly 0.3.0 with an
#      explicit `=` (`--version =0.3.0` or `cargo-pgo@=0.3.0`; cargo reads a
#      bare version as exact too, but the `=` says so): the version verified to keep per-triple
#      rustflags next to both -Cprofile-generate and -Cprofile-use. A
#      different version must be re-verified before this pin moves.
#   4. The pinned rustc accepts the flags while compiling a small function
#      with branches for x86_64-unknown-linux-gnu, so LLVM parses them and
#      emits code under them for the target they ship on.
#   5. The probe can fail: a misspelled option must be rejected with LLVM's
#      "Unknown command line argument", so check 4 is not passing vacuously.
#
# What it cannot see: a variable set by an action or a runner image, or
# rustflags in a config file the workflows do not commit. Run with `bash`:
# the executable bit does not survive core.fileMode=false trees. Needs only
# the toolchain rust-setup installs; no network.
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
release="$root/.github/workflows/release.yml"
pgo="$root/.github/workflows/pgo.yml"
ci="$root/.github/workflows/ci.yml"
key='CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS'

values_in() {
  # Every value of `key: "..."` in file $1, one per line; fails on a line that
  # names the key in any other form, so a reformatted value is an error here
  # rather than a confusing rustc failure later.
  local file="$1" line
  while IFS= read -r line; do
    if [[ "$line" =~ ^[[:space:]]*${key}:[[:space:]]*\"([^\"]*[^\"[:space:]][^\"]*)\"[[:space:]]*$ ]]; then
      printf '%s\n' "${BASH_REMATCH[1]}"
    else
      echo "FAIL: ${file#"$root"/}: ${key} must be a double-quoted, non-blank one-line value:" >&2
      echo "  $line" >&2
      return 1
    fi
  done < <(grep -E "^[[:space:]]*${key}:" "$file" || true)
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# Not a process substitution: values_in's failure must stop the script.
values_in "$release" >"$tmp/rel"
values_in "$pgo" >"$tmp/pgo"
values_in "$ci" >"$tmp/ci"
mapfile -t rel <"$tmp/rel"
mapfile -t pg <"$tmp/pgo"
if [ "${#rel[@]}" -ne 1 ]; then
  echo "FAIL: expected exactly one ${key} in release.yml, found ${#rel[@]}" >&2
  exit 1
fi
if [ "${#pg[@]}" -ne 2 ]; then
  echo "FAIL: expected ${key} in both pgo.yml jobs (pgo, bolt), found ${#pg[@]}" >&2
  exit 1
fi
flags="${rel[0]}"
for v in "${pg[@]}"; do
  if [ "$v" != "$flags" ]; then
    echo "FAIL: release.yml and pgo.yml disagree on ${key}:" >&2
    echo "  release.yml: $flags" >&2
    echo "  pgo.yml:     $v" >&2
    exit 1
  fi
done
if [ "$(cat "$tmp/ci")" != "$flags" ]; then
  echo "FAIL: ci.yml must set ${key} once, for the relative frame-time A/B, to" >&2
  echo "  release.yml: $flags" >&2
  echo "  ci.yml:      $(cat "$tmp/ci")" >&2
  exit 1
fi
echo "ok: release.yml (1) and pgo.yml (${#pg[@]}) and ci.yml (1) set the same flags: $flags"

for f in "$release" "$pgo" "$ci"; do
  # Comment lines are skipped; `[^A-Z_]` keeps the per-triple key itself out.
  if grep -nE '(^|[^A-Z_])(CARGO_ENCODED_RUSTFLAGS|CARGO_BUILD_RUSTFLAGS|RUSTFLAGS)([^A-Z_]|$)' "$f" |
    grep -vE '^[0-9]+:[[:space:]]*#'; then
    echo "FAIL: ${f#"$root"/} sets or mentions a RUSTFLAGS variable outside a comment;" >&2
    echo "      RUSTFLAGS and CARGO_ENCODED_RUSTFLAGS replace ${key}," >&2
    echo "      and CARGO_BUILD_RUSTFLAGS competes with it for any other target" >&2
    exit 1
  fi
done
echo "ok: none of the workflows sets RUSTFLAGS, CARGO_ENCODED_RUSTFLAGS or CARGO_BUILD_RUSTFLAGS"

installs="$(grep -nE 'cargo[[:space:]]+(\+[^[:space:]]+[[:space:]]+)?install([[:space:]].*)?[[:space:]]cargo-pgo' "$pgo" |
  grep -vE '^[0-9]+:[[:space:]]*#' || true)"
if [ -z "$installs" ]; then
  echo "FAIL: found no cargo-pgo install line in pgo.yml to check" >&2
  exit 1
fi
if printf '%s\n' "$installs" | grep -vE -- '(--version[[:space:]=]+=|cargo-pgo@=)0\.3\.0([[:space:]]|$)'; then
  echo "FAIL: pgo.yml installs a cargo-pgo other than 0.3.0; re-verify that it keeps" >&2
  echo "      per-triple rustflags (docs/performance.md) before moving this pin" >&2
  exit 1
fi
echo "ok: pgo.yml pins cargo-pgo 0.3.0"

version="$(rustc --version)"
cat >"$tmp/probe.rs" <<'EOF'
// A function with branches and a loop, so code generation and block layout
// actually run under the flags.
pub fn probe(xs: &[u32], k: u32) -> u32 {
    let mut acc = 0u32;
    for &x in xs {
        if x > k { acc = acc.wrapping_add(x) } else { acc ^= x.rotate_left(3) }
    }
    acc
}
EOF

probe() {
  # Compile the probe with the given flags; its exit status is rustc's.
  local -a extra
  read -r -a extra <<<"$1"
  rustc --crate-type lib --crate-name align_probe -O --target x86_64-unknown-linux-gnu \
    -o "$tmp/probe.rlib" "${extra[@]}" "$tmp/probe.rs" 2>"$tmp/err"
}

if ! probe "$flags"; then
  echo "FAIL: ${version} rejects the release flags:" >&2
  cat "$tmp/err" >&2
  echo "Re-measure or remove them: docs/agents/build-and-frontend.md." >&2
  exit 1
fi
echo "ok: ${version} accepts them"

if probe "-C llvm-args=-align-all-functionz=6"; then
  echo "FAIL: the probe accepted a misspelled LLVM option, so it proves nothing" >&2
  exit 1
fi
if ! grep -q 'Unknown command line argument' "$tmp/err"; then
  echo "FAIL: the misspelled option failed for an unexpected reason:" >&2
  cat "$tmp/err" >&2
  exit 1
fi
echo "ok: the probe rejects a misspelled option as an unknown LLVM argument"
