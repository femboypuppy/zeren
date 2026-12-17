#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
unset ZEREN_APP ZEREN_ORIGIN ZEREN_MANAGED_ENGINE ZEREN_DATA_DIR ZEREN_IPC_PORT \
  ZEREN_EDGE_URL ZEREN_WORKOS_CLIENT_ID ZEREN_CALLBACK_PORT ZEREN_IPC_TOKEN ZEREN_IPC_TOKEN_FILE

(cd "$ROOT" && LUAU_CXXFLAGS=-DNDEBUG cargo build --release -p zeren --bin zeren-engine)
cd "$ROOT/apps/zgx"
ZEREN_ZGX_ENGINE_BIN="$ROOT/target/release/zeren-engine" exec cargo run --release -- "${@:-main}"
