#!/bin/bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="${1:-$ROOT/target/android-core}"
mkdir -p "$OUT/kotlin" "$OUT/jniLibs"
cd "$ROOT"

LIB=""
if command -v cargo-ndk >/dev/null && [[ -n "${ANDROID_NDK_HOME:-}" ]]; then
  ABIS=()
  for abi in ${ZEREN_ANDROID_ABIS:-arm64-v8a x86_64}; do ABIS+=(-t "$abi"); done
  PROFILE="${ZEREN_ANDROID_PROFILE:-mobile}"
  LUAU=()
  if [[ "$PROFILE" == "mobile-dist" ]]; then LUAU=(LUAU_CXXFLAGS=-DNDEBUG); fi
  env ${LUAU[@]+"${LUAU[@]}"} cargo ndk "${ABIS[@]}" --link-libcxx-shared -o "$OUT/jniLibs" \
    build --locked -p zeren-mobile --lib --profile "$PROFILE"
  # A dependency that also declares a cdylib (iroh, for the phone link) leaves
  # its own .so beside the core, which links it statically: keep only ours.
  find "$OUT/jniLibs" -name '*.so' ! -name libzeren_mobile.so ! -name libc++_shared.so -delete
  echo "jniLibs: $OUT/jniLibs"
  if [[ "$PROFILE" == "mobile-dist" ]]; then
    for abi in ${ZEREN_ANDROID_ABIS:-arm64-v8a x86_64}; do
      so="$OUT/jniLibs/$abi/libzeren_mobile.so"
      [[ -f "$so" ]] || { echo "error: no $so after the build" >&2; exit 1; }
      if LC_ALL=C grep -aqE 'VM[\\/]src[\\/]l[a-z]+\.cpp' "$so"; then
        echo "error: $so was built with Luau's asserts: build it with LUAU_CXXFLAGS=-DNDEBUG" >&2
        exit 1
      fi
    done
  fi
  first="$(set -- ${ZEREN_ANDROID_ABIS:-arm64-v8a x86_64}; echo "$1")"
  LIB="$OUT/jniLibs/$first/libzeren_mobile.so"
else
  echo "note: cargo-ndk / ANDROID_NDK_HOME not found — skipped the .so build"
  cargo build --locked -p zeren-mobile --lib --profile mobile
  LIB="$ROOT/target/mobile/libzeren_mobile.$([[ "$(uname)" == Darwin ]] && echo dylib || echo so)"
fi

cargo build --locked -p zeren-mobile-bindgen --profile mobile
"$ROOT/target/mobile/uniffi-bindgen" generate --library "$LIB" --language kotlin \
  --no-format --out-dir "$OUT/kotlin"
echo "kotlin bindings: $OUT/kotlin"
