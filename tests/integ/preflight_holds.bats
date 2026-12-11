#!/usr/bin/env bats
# session-preflight.sh: a session started while a fleet hold is set must see it at turn 1,
# because the coordinator's messages only reached the sessions running at the time.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  gh_script 'exit 1'

  REPO="$SANDBOX/repo"
  mkdir -p "$REPO"
  git -C "$REPO" init -q .
  git -C "$REPO" config user.email t@example.com
  git -C "$REPO" config user.name tester
  echo hello > "$REPO/a.txt"
  git -C "$REPO" add -A
  git -C "$REPO" commit -qm "first commit"
  export CLAUDE_PROJECT_DIR="$REPO"

  DEPLOY="$SANDBOX/shared-hooks"
  mkdir -p "$DEPLOY"
  cp "$REPO_ROOT/.config/shared-hooks/session-preflight.sh" \
     "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$DEPLOY/"

  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  unset CLAUDE_CODE_SESSION_ATTENDED AGENT_QUEUE_ITEM
}

context() {
  bash "$DEPLOY/session-preflight.sh" </dev/null 2>/dev/null \
    | jq -r '.hookSpecificOutput.additionalContext // empty' 2>/dev/null
}

@test "an active hold is printed with who set it and why" {
  "$REPO_ROOT/.local/bin/agent-hold" set unity-tests --by cap-concurrent "96 C, 16 editors"
  run context
  assert_success
  assert_output --partial 'Active holds'
  assert_output --partial 'unity-tests since'
  assert_output --partial 'by cap-concurrent: 96 C, 16 editors'
}

@test "a hold's grants show beside its reason, so a granted row reads as free to run (ar-5236)" {
  "$REPO_ROOT/.local/bin/agent-hold" set unity-tests --by coordinator "lockdown"
  "$REPO_ROOT/.local/bin/agent-hold" grant unity-tests hc-952 ar-4938
  run context
  assert_success
  assert_output --partial 'by coordinator: lockdown (granted: hc-952,ar-4938)'
}

@test "a session the human opened reads a hold as a warning; a dispatched one, attended too, is stopped by it" {
  "$REPO_ROOT/.local/bin/agent-hold" set unity-tests --by human --until "+12 hours" "lockdown"
  CLAUDE_CODE_SESSION_ATTENDED=1 run context
  assert_success
  assert_output --partial 'Active holds (a warning'
  assert_output --partial 'unity-tests since'
  refute_output --partial 'do not start work'
  CLAUDE_CODE_SESSION_ATTENDED=1 AGENT_QUEUE_ITEM=ar-1 run context
  assert_output --partial 'do not start work on these until released'
  run context
  assert_output --partial 'do not start work on these until released'
}

@test "a hold past its until is over, so it shows no more; one still in force does (ar-6059)" {
  "$REPO_ROOT/.local/bin/agent-hold" set unity-tests --by human --until "+12 hours" "lockdown"
  run context
  assert_output --partial 'unity-tests since'
  sed -i "s/^until: .*/until: $(date -d '-1 minute' +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/unity-tests"
  run context
  assert_success
  refute_output --partial 'Active holds'
}

@test "no hold, no block" {
  run context
  assert_success
  assert_output --partial 'Session Preflight'
  refute_output --partial 'Active holds'
}

@test "a released hold disappears" {
  "$REPO_ROOT/.local/bin/agent-hold" set unity-tests --by c "hot"
  "$REPO_ROOT/.local/bin/agent-hold" release unity-tests
  run context
  refute_output --partial 'Active holds'
}

# ar-8860: a hold's by: name resolves to a live Claude session in the fleet state document, so a
# session's context says the coordinator is reachable instead of leaving it to guess.
state_doc() {
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  jq -n --arg at "${2:-$(date +%s)}" --arg rows "$1" '{schema: 1, generated_epoch: ($at | tonumber), sessions: ($rows | fromjson)}' \
    > "$FLEET_STATE_FILE"
}

@test "a hold's by: label that names a live session reads as messageable (ar-8860)" {
  state_doc '[{"target":"hub/dotfiles:1","session_id":"sid-1","labels":["coordinator"],"harness":"claude"}]'
  "$REPO_ROOT/.local/bin/agent-hold" set unity-tests --by coordinator "lockdown"
  run context
  assert_success
  assert_output --partial 'by coordinator: lockdown (setter live: hub/dotfiles:1 - message it with SendMessage'
}

@test "a by: that is a tmux target, with or without its server, or a session id resolves (ar-8860)" {
  state_doc '[{"target":"hub/dotfiles:2","session_id":"sid-2","labels":[],"harness":"claude"}]'
  for by in hub/dotfiles:2 dotfiles:2 sid-2; do
    "$REPO_ROOT/.local/bin/agent-hold" set unity-tests --by "$by" "lockdown"
    run context
    assert_output --partial 'setter live: hub/dotfiles:2'
  done
}

@test "a by: no live session answers to, a stale document or a non-Claude row names no setter (ar-8860)" {
  state_doc '[{"target":"hub/dotfiles:1","session_id":"sid-1","labels":["coordinator"],"harness":"codex"}]'
  "$REPO_ROOT/.local/bin/agent-hold" set unity-tests --by coordinator "lockdown"
  run context
  assert_output --partial 'by coordinator: lockdown'
  refute_output --partial 'setter live'
  state_doc '[{"target":"hub/dotfiles:1","session_id":"sid-1","labels":["coordinator"],"harness":"claude"}]' 1000
  run context
  refute_output --partial 'setter live'
  state_doc '[{"target":"hub/dotfiles:1","session_id":"sid-1","labels":["coordinator"],"harness":"claude"}]'
  "$REPO_ROOT/.local/bin/agent-hold" set unity-tests --by someone-else "lockdown"
  run context
  refute_output --partial 'setter live'
}
