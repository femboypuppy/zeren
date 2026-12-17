#!/bin/sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
data=${1:?usage: install.sh <data-dir> <port> [plugin ...]}
port=${2:?usage: install.sh <data-dir> <port> [plugin ...]}
shift 2
case "$port" in 27654) echo "refusing the production engine's port" >&2; exit 1 ;; esac
[ -d "$data" ] || { echo "no such data dir: $data (the engine makes it)" >&2; exit 1; }
real=$(cd "$data" && pwd -P)
for prod in "$HOME/.zeren" "$HOME/.comet-native"; do
  prod_real=$( (cd "$prod" 2>/dev/null && pwd -P) || echo "$prod")
  for p in "$prod" "$prod_real"; do
    case "$real" in "$p" | "$p"/*) echo "refusing the production engine's data ($prod)" >&2; exit 1 ;; esac
  done
done
if [ $# -eq 0 ]; then
  for dir in "$here"/*/; do
    if [ -f "$dir/zeron-plugin.json" ]; then set -- "$@" "$(basename "$dir")"; fi
  done
fi
zeren=${ZEREN_BIN:-$root/target/debug/zeren}
mkdir -p "$data/plugins"
for id in "$@"; do
  rm -rf "$data/plugins/$id"
  cp -R "$here/$id" "$data/plugins/$id"
  cp "$root/apps/zgx/plugins-sdk/zeren.luau" "$data/plugins/$id/zeren.luau"
done
sleep 1
for id in "$@"; do
  env -u ZEREN_IPC_TOKEN ZEREN_IPC_PORT="$port" ZEREN_DATA_DIR="$data" ZEREN_IPC_TOKEN_FILE="$data/ipc-token" "$zeren" plugin sign "$id"
done
env -u ZEREN_IPC_TOKEN ZEREN_IPC_PORT="$port" ZEREN_DATA_DIR="$data" ZEREN_IPC_TOKEN_FILE="$data/ipc-token" "$zeren" plugin list
