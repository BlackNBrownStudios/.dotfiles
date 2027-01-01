#!/usr/bin/env bats
# agent-queue first-edit: a hand session with no queue item is told once, at its first edit, to record it with
# `agent-queue add --running`; a session with an item, a headless run and a subagent are told nothing.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  AQ="$BATS_TEST_DIRNAME/../../.local/bin/agent-queue"
  D="$BATS_TEST_TMPDIR"
  mkdir -p "$D/bin" "$D/home" "$D/queue/running" "$D/queue/review"
  export HOME="$D/home" ITEM_FIRST_EDIT_STATE="$D/state" PATH="$D/bin:$PATH" AGENT_QUEUE_DIR="$D/queue"
  export SETTINGS_REGISTRY="$BATS_TEST_DIRNAME/../fixtures/settings/settings.json" SETTINGS_OVERRIDES="$D/overrides"
  unset AGENT_QUEUE_ITEM
  export AGENT_CALLER_FAKE='{"kind":"human","claude":true,"headless":false}'
  cat >"$D/bin/agent-panel" <<'EOF'
#!/usr/bin/env bash
[ "${1:-}" = caller ] && printf '%s\n' "$AGENT_CALLER_FAKE"
EOF
  chmod +x "$D/bin/agent-panel"
}

# item STATE SLUG SESSIONS: a queue item in STATE whose sessions: header is SESSIONS.
item() {
  printf 'slug: %s\nsessions: %s\n---\ntask\n' "$2" "$3" >"$D/queue/$1/20261231-$2.md"
}

# edit [<session id>] [<file>] [<agent id>]: one Edit call's hook output; $MODE is its permission_mode.
edit() {
  jq -nc --arg s "${1:-s1}" --arg f "${2:-$D/work.txt}" --arg a "${3:-}" --arg d "$D" --arg m "${MODE:-bypassPermissions}" \
    '{session_id:$s, cwd:$d, permission_mode:$m, tool_name:"Edit", tool_input:{file_path:$f}} + (if $a == "" then {} else {agent_id:$a} end)' |
    "$AQ" first-edit
}

@test "a session with no item is told once, at its first edit, and never denied" {
  run edit s1
  assert_success
  assert_output --partial 'item-first-edit: '
  assert_output --partial 'agent-queue add --running --project'
  run jq -r '.hookSpecificOutput | "\(.hookEventName) \(.permissionDecision // "none")"' <<<"$output"
  assert_output 'PreToolUse none'
  run edit s1
  assert_success
  assert_output ''
  # A second session is told on its own first edit.
  run edit s2
  assert_output --partial 'item-first-edit: '
}

@test "negative control: \$AGENT_QUEUE_ITEM, a caller item, a headless run and a recorded item are told nothing" {
  AGENT_QUEUE_ITEM=x run edit s1
  assert_output ''
  AGENT_CALLER_FAKE='{"kind":"dispatch","claude":true,"item":"x"}' run edit s2
  assert_output ''
  AGENT_CALLER_FAKE='{"kind":"session","claude":true,"headless":true}' run edit s3
  assert_output ''
  item running a-run "s0 s4"
  item review a-rev s5
  run edit s4
  assert_output ''
  run edit s5
  assert_output ''
  # Each found an item, so a later edit after the item moves on is still told nothing.
  rm "$D"/queue/running/*.md "$D"/queue/review/*.md
  run edit s4
  assert_output ''
  # A session id that is only a prefix of a recorded one is not recorded.
  item running a-run s66
  run edit s6
  assert_output --partial 'item-first-edit: '
}

@test "an edit manual mode denies and a queue that cannot be read do not use up the one telling" {
  MODE=default run edit s1
  assert_output ''
  AGENT_QUEUE_DIR="$D/no-queue" run edit s1
  assert_output ''
  run edit s1
  assert_output --partial 'item-first-edit: '
}

@test "a subagent's edit and a plan-file write do not use up the session's one telling" {
  run edit s1 "$D/work.txt" agent-1
  assert_output ''
  run edit s1 "$HOME/.claude/plans/p.md"
  assert_output ''
  run edit s1 "$HOME/.agent/plans/_live/p.md"
  assert_output ''
  run edit s1
  assert_output --partial 'item-first-edit: '
}
