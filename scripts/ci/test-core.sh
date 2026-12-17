#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

skip=" codex_availability windows_native managed_install muse_account_live pi_live omp_live real_acp_lifecycle real_quiet_survey coordinator "
tests=()
for f in crates/harness/tests/*.rs crates/preview/tests/*.rs crates/doc/tests/*.rs; do
  name="$(basename "$f" .rs)"
  [[ "$skip" == *" $name "* ]] || tests+=(--test "$name")
done
for t in misc geometry session_publication restart_resume side_chats message_queue voice_runtime device_routing device_room plugin_services restart_hook agent_session_import agent_switch provider_switch; do
  tests+=(--test "$t")
done

exec cargo nextest run --config-file scripts/ci/nextest.toml --locked --no-fail-fast \
  -p zeren-harness -p zeren-engine -p zeren-sync -p zeren-update -p zeren-doc -p zeren-preview \
  -p zeren-mcp -p zeren-proto -p zeren-rpc -p zeren-orb -p zeren-voice-session -p zeren-voice-media \
  -p zeren-cli -p zeren-launch -p zeren-notify -p zeren-voice \
  --features zeren-harness/native-fixture \
  --lib --bins "${tests[@]}" \
  -E 'not ((package(zeren-proto) & not test(voice)) | (package(zeren-rpc) & kind(lib)))' "$@"
