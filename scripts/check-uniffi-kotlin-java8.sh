#!/usr/bin/env bash
# Fail if UniFFI's generated Kotlin calls an API the app's minSdk lacks.
#
# Usage: scripts/check-uniffi-kotlin-java8.sh <rustynes_mobile.kt>
#
# UniFFI 0.33 (v3.7.2) generates Kotlin that calls
# `java.lang.ref.Reference.reachabilityFence`, a Java 9 API Android provides
# only from API 28, unless `[bindings.kotlin] java_8_compatible = true` is in
# effect. The app's minSdk is 26, so a binding generated without that setting
# compiles, passes every JVM unit test, and then throws NoSuchMethodError on an
# Android 8.0 / 8.1 device the first time an object crosses the FFI.
# `crates/rustynes-mobile/uniffi.toml` sets it; uniffi-bindgen picks that file
# up from the crate root in library mode, with no flag (0.33's `--config` takes
# a different, global format and rejects this file). This check is what fails
# if the file stops being read, is moved, or the setting is renamed again, as
# 0.33 renamed `disable_java_cleaner`.
set -euo pipefail

kt="${1:?usage: $0 <generated rustynes_mobile.kt>}"
if [ ! -s "$kt" ]; then
  echo "::error::$kt is missing or empty"
  exit 1
fi
# Match the CALL, not the word: the Java 8 form names `reachabilityFence` in a
# comment and in its `reachabilityFenceWorkaround` field.
if grep -nE 'reachabilityFence[[:space:]]*\(' "$kt"; then
  echo "::error::$kt calls Reference.reachabilityFence (Java 9 / Android API 28)," \
    "but minSdk is 26: UniFFI's java_8_compatible setting (crates/rustynes-mobile/uniffi.toml) was not applied"
  exit 1
fi
echo "OK: $kt has no reachabilityFence call (java_8_compatible in effect)"
