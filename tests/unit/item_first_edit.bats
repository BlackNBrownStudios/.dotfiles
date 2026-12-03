#!/usr/bin/env bats
# item-first-edit.sh: a hand session with no queue item is told once, at its first edit, to record it with
# `agent-queue add --running`; a session with an item, a headless run and a subagent are told nothing.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  HOOK="$BATS_TEST_DIRNAME/../../.claude/hooks/item-first-edit.sh"
  D="$BATS_TEST_TMPDIR"
  mkdir -p "$D/bin" "$D/home"
  export HOME="$D/home" ITEM_FIRST_EDIT_STATE="$D/state" PATH="$D/bin:$PATH"
  export SETTINGS_REGISTRY="$BATS_TEST_DIRNAME/../fixtures/settings/settings.json" SETTINGS_OVERRIDES="$D/overrides"
  unset AGENT_QUEUE_ITEM
  export AGENT_CALLER_FAKE='{"kind":"human","claude":true,"headless":false}'
  cat >"$D/bin/agent-panel" <<'EOF'
#!/usr/bin/env bash
[ "${1:-}" = caller ] && printf '%s\n' "$AGENT_CALLER_FAKE"
EOF
  # agent-queue mine --sid: the fixture mine.rc is its exit (0 one item, 2 several, 1 none); mine.err its stderr.
  cat >"$D/bin/agent-queue" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$D/aq.calls"
[ ! -e "$D/mine.err" ] || cat "$D/mine.err" >&2
exit \$(cat "$D/mine.rc" 2>/dev/null || echo 1)
EOF
  chmod +x "$D/bin/agent-panel" "$D/bin/agent-queue"
}

# edit [<session id>] [<file>] [<agent id>]: one Edit call's hook output; $MODE is its permission_mode.
edit() {
  jq -nc --arg s "${1:-s1}" --arg f "${2:-$D/work.txt}" --arg a "${3:-}" --arg d "$D" --arg m "${MODE:-bypassPermissions}" \
    '{session_id:$s, cwd:$d, permission_mode:$m, tool_name:"Edit", tool_input:{file_path:$f}} + (if $a == "" then {} else {agent_id:$a} end)' |
    bash "$HOOK"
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
  run grep -c 'mine --sid s1' "$D/aq.calls"
  assert_output 1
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
  # The three above answer before the queue is read.
  [ ! -e "$D/aq.calls" ]
  echo 0 >"$D/mine.rc"
  run edit s4
  assert_output ''
  echo 2 >"$D/mine.rc"
  run edit s5
  assert_output ''
  run grep -c -e 'mine --sid s4' -e 'mine --sid s5' "$D/aq.calls"
  assert_output 2
  # Each found an item, so a later edit does not read the queue again.
  rm "$D/mine.rc"
  run edit s4
  assert_output ''
  run grep -c 'mine --sid s4' "$D/aq.calls"
  assert_output 1
}

@test "an edit manual mode denies and a queue that cannot be read do not use up the one telling" {
  MODE=default run edit s1
  assert_output ''
  [ ! -e "$D/aq.calls" ]
  echo 'agent-queue: could not read the queue' >"$D/mine.err"
  run edit s1
  assert_output ''
  rm "$D/mine.err"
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

@test "hook.item-first-edit.MODE off tells nothing and spends no telling; back on, the first edit is told" {
  printf 'hook.item-first-edit.MODE|off|0||t\n' >"$SETTINGS_OVERRIDES"
  run edit s1
  assert_success
  assert_output ''
  [ ! -e "$D/aq.calls" ]
  : >"$SETTINGS_OVERRIDES"
  run edit s1
  assert_output --partial 'item-first-edit: '
}
