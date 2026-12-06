#!/usr/bin/env bats
# agent-queue starts a store sync as it exits only for a verb that can write: a read verb (AQ_READ_VERBS) starts
# none, since every status reader polls them (ar-7705). store-sync is a stub that logs each call; agent-queue is the
# real one on a sandbox queue inside the sandbox store ($HOME/.agent), where the hook is armed.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  AQ="$REPO_ROOT/.local/src/agent-queue/agent-queue"
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0
  unset AGENT_STORE_DIR AGENT_STORE_HOOK
  SYNC_LOG="$SANDBOX/sync.log"
  printf '#!/usr/bin/env bash\necho "store-sync $*" >> "%s"\n' "$SYNC_LOG" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,waiting,review,done}
  printf 'slug: one\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-05T10:00:00Z\n---\nfix the menu\n' \
    > "$AGENT_QUEUE_DIR/queued/20261205-100000-one.md"
  : > "$SYNC_LOG"
}

@test "list, show, stats and gate start no store sync" {
  agent-queue list --json --state all >/dev/null
  agent-queue show one --json >/dev/null
  agent-queue stats --json >/dev/null
  agent-queue gate after/none >/dev/null || true
  agent-queue --help >/dev/null
  run cat "$SYNC_LOG"
  assert_output ''
}

@test "a write verb still pushes as it exits (negative control: set starts store-sync --now --bg)" {
  agent-queue set one note=hi >/dev/null
  run cat "$SYNC_LOG"
  assert_output 'store-sync --now --bg'
}

@test "every read verb is one the entry point dispatches, so a renamed verb cannot linger in the list" {
  verbs=$(sed -n 's/^AQ_READ_VERBS="\(.*\)"$/\1/p' "$AQ")
  [ -n "$verbs" ]
  dispatched=$(sed -n '/^command -v jq/,/^esac/s/^  \([a-z| -]*\)).*/\1/p' "$AQ" | tr '|' '\n' | tr -d ' ')
  for v in $verbs; do grep -qx -- "$v" <<<"$dispatched" || fail "not dispatched: $v"; done
  run grep -qx -- nosuchverb <<<"$dispatched"
  assert_failure
}
