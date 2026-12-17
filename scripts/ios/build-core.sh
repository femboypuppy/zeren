#!/bin/bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PLATFORM="${1:-${PLATFORM_NAME:-iphonesimulator}}"
case "$PLATFORM" in
  iphonesimulator)
    case "$(uname -m)" in
      x86_64) TARGET=x86_64-apple-ios ;;
      arm64) TARGET=aarch64-apple-ios-sim ;;
      *) echo "error: unsupported simulator host architecture" >&2; exit 1 ;;
    esac
    ;;
  iphoneos) TARGET=aarch64-apple-ios ;;
  *) echo "error: unsupported platform $PLATFORM" >&2; exit 1 ;;
esac
PROFILE=mobile
if [[ "${CONFIGURATION:-Debug}" == "Release" ]]; then PROFILE=mobile-dist; fi
LUAU_ENV=""
if [[ "$PROFILE" == "mobile-dist" ]]; then LUAU_ENV="LUAU_CXXFLAGS=-DNDEBUG"; fi

OUT="$ROOT/target/ios-core/$PLATFORM"
mkdir -p "$OUT/include"

if [[ "${ZEREN_SKIP_CORE:-}" == "1" && -f "$OUT/libzeren_mobile.a" ]]; then
  echo "note: ZEREN_SKIP_CORE=1 — reusing $OUT/libzeren_mobile.a"
  exit 0
fi

CARGO_DIRS="$HOME/.cargo/bin"
if FOUND="$(command -v cargo)"; then CARGO_DIRS="$(dirname "$FOUND"):$CARGO_DIRS"; fi
KEEP=()
for name in CARGO_HOME RUSTUP_HOME; do
  if [[ -n "${!name:-}" ]]; then KEEP+=("$name=${!name}"); fi
done
run_cargo() {
  env -i HOME="$HOME" USER="${USER:-}" TERM="${TERM:-dumb}" \
    ${KEEP[@]+"${KEEP[@]}"} \
    PATH="$CARGO_DIRS:/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
    IPHONEOS_DEPLOYMENT_TARGET=26.0 \
    CARGO_TARGET_DIR="$ROOT/target" \
    ${CORE_ENV:-} \
    cargo "$@"
}

cd "$ROOT"
CORE_ENV="$LUAU_ENV" run_cargo build --locked -p zeren-mobile --lib --profile "$PROFILE" --target "$TARGET"
run_cargo build --locked -p zeren-mobile --bin uniffi-bindgen --features bindgen --profile mobile

LIB="$ROOT/target/$TARGET/$PROFILE/libzeren_mobile.a"
if [[ "$PROFILE" == "mobile-dist" ]] && LC_ALL=C grep -aqE 'VM[\\/]src[\\/]l[a-z]+\.cpp' "$LIB"; then
  echo "error: $LIB was built with Luau's asserts: build it with LUAU_CXXFLAGS=-DNDEBUG" >&2
  exit 1
fi
cp -p "$LIB" "$OUT/libzeren_mobile.a"

GEN="$OUT/gen"
"$ROOT/target/mobile/uniffi-bindgen" generate --library "$LIB" --language swift --out-dir "$GEN" >/dev/null
cp "$GEN/zeren_coreFFI.h" "$OUT/include/zeren_coreFFI.h"
cp "$GEN/zeren_coreFFI.modulemap" "$OUT/include/module.modulemap"
refresh() { mkdir -p "$(dirname "$2")"; cmp -s "$1" "$2" || cp "$1" "$2"; }
refresh "$GEN/zeren_core.swift" "$ROOT/apps/ios/Zeren/Core/Generated/zeren_core.swift"
refresh "$GEN/zeren_coreFFI.h" "$ROOT/apps/ios/CoreFFI/zeren_coreFFI.h"
refresh "$GEN/zeren_coreFFI.modulemap" "$ROOT/apps/ios/CoreFFI/module.modulemap"
