#!/usr/bin/env bats
# session-preflight.sh at SessionStart: it answers with no network call and no queue write, waits
# little on the queue lock, and snapshots the dirt a session starts with.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  gh_script 'exit 1'
  REPO="$SANDBOX/repo"
  mkdir -p "$REPO"
  git -C "$REPO" init -q .
  export CLAUDE_PROJECT_DIR="$REPO"

  DEPLOY="$SANDBOX/shared-hooks"
  mkdir -p "$DEPLOY"
  cp "$REPO_ROOT/.config/shared-hooks/session-preflight.sh" "$REPO_ROOT/.config/shared-hooks/stop-session-changes.py" "$DEPLOY/"
  # The copied deploy has no ../../.local/bin/agent-core: a stub that names no state document. It is off PATH, so the
  # project verbs (`agent-core project for-path`) still answer from the real build the sandbox put there.
  printf '#!/usr/bin/env bash\n[ "$*" = "state file" ] && echo "%s/no-state.json"\n' "$SANDBOX" > "$SANDBOX/state-core"
  chmod +x "$SANDBOX/state-core"
  export PREFLIGHT_AGENT_CORE="$SANDBOX/state-core"
  unset CLAUDE_CODE_ENTRYPOINT
}

start() { echo '{"source":"startup","session_id":"sid-1"}' | bash "$DEPLOY/session-preflight.sh"; }

@test "the hook makes no network call and no queue write: no gh, no agent-queue claim, even for a queue item" {
  # gh was 430 ms of every start and the claim waited on the queue lock; reading the item stays.
  gh_script 'echo "gh $*" >> "$SANDBOX/calls.log"; exit 1'
  printf '#!/usr/bin/env bash\n[ "$1" = show ] || echo "agent-queue $*" >> "%s/calls.log"\nexit 1\n' "$SANDBOX" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  AGENT_QUEUE_ITEM=some-item run start
  assert_success
  assert_output --partial 'Session Preflight: repo'
  [ ! -e "$SANDBOX/calls.log" ] || fail "the hook called: $(cat "$SANDBOX/calls.log")"
}

@test "the queue read waits 1s on the queue lock, not ten, and a lock timeout (exit 75) still answers (ar-2756)" {
  printf '#!/usr/bin/env bash\necho "${AGENT_QUEUE_LOCK_WAIT-unset}" > "%s/wait.log"\nexit 75\n' "$SANDBOX" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  AGENT_QUEUE_ITEM=some-item run start
  assert_success
  assert_output --partial 'Session Preflight: repo'
  assert_equal "$(cat "$SANDBOX/wait.log")" 1
}

@test "SessionStart snapshots old dirt and preserves it across resume" {
  echo old > "$REPO/theme.conf"
  run start
  assert_success
  run python3 "$DEPLOY/stop-session-changes.py" changed "$REPO" sid-1
  assert_success
  assert_output ''
  echo new > "$REPO/theme.conf"
  echo '{"source":"resume","session_id":"sid-1"}' | bash "$DEPLOY/session-preflight.sh" >/dev/null
  run python3 "$DEPLOY/stop-session-changes.py" changed "$REPO" sid-1
  assert_success
  assert_output 'theme.conf'
}
