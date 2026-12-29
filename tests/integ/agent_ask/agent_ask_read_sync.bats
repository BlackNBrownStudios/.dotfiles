#!/usr/bin/env bats
# agent-ask starts a store sync as it exits only for a verb that can write: a read verb (READ_VERBS and the VERBS table
# in src/ask/cli.rs) starts none, since the hub and every board poll `list`, and a sync per read committed and merged
# the store the hub watches, which started its next read (razer, 2026-12-07). store-sync is a stub that logs each call;
# agent-ask is the real one on the sandbox store ($HOME/.agent), where the hook is armed. agent-queue's twin:
# agent_queue_read_sync.bats. That each READ_VERBS entry is a verb main serves is cli.rs's unit test.
# shard-seconds: 3 (an estimate, never measured)

load 'common'

sync_stub() {
  unset AGENT_STORE_DIR AGENT_STORE_HOOK
  SYNC_LOG="$SANDBOX/sync.log"
  printf '#!/usr/bin/env bash\necho "store-sync $*" >> "%s"\n' "$SYNC_LOG" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  : > "$SYNC_LOG"
}

# The read verbs main serves before any sync (its VERBS table) and the ones it skips the sync for (READ_VERBS).
CLI_RS="$BATS_TEST_DIRNAME/../../../.local/src/fleet/src/ask/cli.rs"
NATIVE_READ_VERBS="list count show decision answer-names resumable"
read_verbs() { sed -n '/^const READ_VERBS/,/^];/p' "$CLI_RS" | grep -o '"[^"]*"' | tr -d '"'; }

# asks_sum: one checksum over every ask file in the sandbox store.
asks_sum() { find "$HOME/.agent/asks" -type f -exec md5sum {} + | sort | md5sum; }

@test "no read verb starts a store sync, whether it succeeds or dies on its arguments" {
  sync_stub
  [ -n "$(read_verbs)" ]
  local id before; id="$(post demo 'merge it?')"
  : > "$SYNC_LOG"
  before=$(asks_sum)
  for v in $NATIVE_READ_VERBS $(read_verbs); do
    "$AGENT_ASK" "$v" </dev/null >/dev/null 2>&1 || true
    "$AGENT_ASK" "$v" "$id" </dev/null >/dev/null 2>&1 || true
  done
  "$AGENT_ASK" list --all --pending >/dev/null
  "$AGENT_ASK" list --all --answered --since 14d >/dev/null
  "$AGENT_ASK" >/dev/null 2>&1 || true
  run cat "$SYNC_LOG"
  assert_output ''
  # A listed verb that wrote would be stranded until the timer: the asks must read the same after.
  assert_equal "$(asks_sum)" "$before"
}

@test "a write verb still pushes as it exits (negative control: post starts store-sync --now --bg)" {
  sync_stub
  post demo 'ship it?' >/dev/null
  run cat "$SYNC_LOG"
  assert_output 'store-sync --now --bg'
}
