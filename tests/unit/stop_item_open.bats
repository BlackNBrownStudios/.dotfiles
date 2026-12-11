#!/usr/bin/env bats
# stop-post.d/91-item-open.sh: a dispatched session that ends its turn with its queue item running, no
# PR, no ask and no background run is blocked once with the closes to choose from, so reap does not
# fail the item as stopped once its window goes (ar-8790 cause C). Every other Stop passes untouched.
# A background run is a process holding <tmp>/claude-<uid>/<cwd>/<sid>/tasks/<id>.output open; the
# tests hold one from the test process itself, so nothing sleeps and nothing is left running.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  CHECK="$REPO_ROOT/.claude/hooks/stop-post.d/91-item-open.sh"
  # The check scans every process, and bats may run tests in parallel, so each test's session id is its own.
  S="sid-$BATS_TEST_NUMBER-$$"
  export CLAUDE_CODE_SESSION_ATTENDED=1 AGENT_QUEUE_ITEM=item-1 CALLS="$SANDBOX/calls"
  export AGENT_ASK_ROOT="$SANDBOX/asks" FLEET_SHEPHERD_DIR="$SANDBOX/shepherd"
  mkdir -p "$AGENT_ASK_ROOT/agent-runtime" "$FLEET_SHEPHERD_DIR/labels" "$SANDBOX/bin"
  : > "$CALLS"
  # agent-queue show item-1 --json: the item from $ITEM_STATE, $ITEM_SESSIONS, $ITEM_FROM, $ITEM_TAGS, $ITEM_PR,
  # $ITEM_OPEN_PR and $ITEM_REPORT; any other slug is unknown (exit 1).
  cat > "$SANDBOX/bin/agent-queue" <<'EOF'
#!/bin/bash
echo "agent-queue $*" >> "$CALLS"
[ "$1 $2" = "show item-1" ] || exit 1
jq -n --arg st "$ITEM_STATE" --arg s "$ITEM_SESSIONS" --arg f "${ITEM_FROM:-}" --arg t "${ITEM_TAGS:-}" --arg p "${ITEM_PR:-}" \
  --arg o "${ITEM_OPEN_PR:-}" --arg r "${ITEM_REPORT:-}" \
  '{slug: "item-1", state: $st, sessions: $s, from: $f, tags: $t} + (if $p != "" then {pr: $p} else {} end)
   + (if $o != "" then {open_pr: $o} else {} end) + (if $r != "" then {report: $r} else {} end)'
EOF
  chmod +x "$SANDBOX/bin/agent-queue"
  export AGENT_QUEUE_BIN="$SANDBOX/bin/agent-queue" ITEM_STATE=running ITEM_FROM="board:agent-runtime:ar-1" ITEM_SESSIONS="old-sid $S"
}

teardown() { exec 9>&- 2>/dev/null || true; }

stop_payload() { printf '{"session_id":"%s","stop_hook_active":%s}' "${1:-$S}" "${2:-false}"; }

# ask <id> <status> [claude_session] [task] [parked_until]: an ask file in the sandbox store.
ask() {
  printf 'id: %s\nproject: agent-runtime\nclaude_session: %s\ntask: %s\nstatus: %s\nparked_until: %s\n' \
    "$1" "${3:-}" "${4:-}" "$2" "${5:-}" > "$AGENT_ASK_ROOT/agent-runtime/$1.md"
}

blocks() {
  assert_success
  [ "$(jq -r .decision <<<"$output")" = block ]
}

passes() {
  assert_success
  assert_output ''
}

@test "an item still running with no PR, ask or background run is blocked with the closes to choose from" {
  ask other answered "$S" item-1
  run bash "$CHECK" <<<"$(stop_payload)"
  blocks
  local r; r=$(jq -r .reason <<<"$output")
  [[ "$r" == "item-open: your queue item item-1 still reads running"* ]]
  [[ "$r" == *"a background agent, a Monitor or a scheduled wake"* ]]
  [[ "$r" == *"agent-queue set item-1 pr=<owner>/<repo>#<N>; agent-queue move item-1 review"* ]]
  [[ "$r" == *"agent-queue return item-1 --why"*"--gate after/"* ]]
  [[ "$r" == *"agent-queue drop item-1 --done-by"*"agent-queue move item-1 done --status ok"* ]]
  [[ "$r" == *"agent-ask post"*"agent-queue move item-1 waiting"* ]]
  grep -qxF "agent-queue show item-1 --json" "$CALLS"
}

@test "an item done, in review or waiting passes" {
  local st
  for st in done review waiting queued; do
    ITEM_STATE=$st run bash "$CHECK" <<<"$(stop_payload)"
    passes
  done
}

@test "an open ask this session posted, parked or not, passes; an answered one does not" {
  ask a1 pending "$S"
  run bash "$CHECK" <<<"$(stop_payload)"
  passes
  ask a1 pending "$S" "" 2099-01-01
  run bash "$CHECK" <<<"$(stop_payload)"
  passes
  ask a1 answered "$S"
  run bash "$CHECK" <<<"$(stop_payload)"
  blocks
}

@test "an open ask naming the item passes, though another session posted it" {
  ask a2 pending other-sid item-1
  run bash "$CHECK" <<<"$(stop_payload)"
  passes
  # NEGATIVE CONTROL: an open ask of another session about another item holds nothing here.
  ask a2 pending other-sid item-2
  run bash "$CHECK" <<<"$(stop_payload)"
  blocks
}

@test "a background run of this session still going passes; one of another session does not" {
  mkdir -p "$SANDBOX/claude-1000/-repo/$S/tasks" "$SANDBOX/claude-1000/-repo/other-$S/tasks"
  exec 9>"$SANDBOX/claude-1000/-repo/other-$S/tasks/bq1.output"
  run bash "$CHECK" <<<"$(stop_payload)"
  blocks
  exec 9>&-
  exec 9>"$SANDBOX/claude-1000/-repo/$S/tasks/bq1.output"
  run bash "$CHECK" <<<"$(stop_payload)"
  passes
}

@test "a landing-train item passes, by its from: stamp or its tag" {
  ITEM_FROM=auto:train run bash "$CHECK" <<<"$(stop_payload)"
  passes
  ITEM_TAGS="ui auto:train" run bash "$CHECK" <<<"$(stop_payload)"
  passes
  # NEGATIVE CONTROL: a tag that only contains the word is no train item.
  ITEM_TAGS="auto:trainee" run bash "$CHECK" <<<"$(stop_payload)"
  blocks
}

@test "an item that records a PR, an open PR or a report passes: reap settles it by that" {
  ITEM_PR="o/r#12" run bash "$CHECK" <<<"$(stop_payload)"
  passes
  ITEM_OPEN_PR="o/r#13" run bash "$CHECK" <<<"$(stop_payload)"
  passes
  ITEM_REPORT="nothing to change: the code already does it" run bash "$CHECK" <<<"$(stop_payload)"
  passes
}

@test "an item that does not name this session passes: a claude started from its pane inherited the env" {
  ITEM_SESSIONS="old-sid" run bash "$CHECK" <<<"$(stop_payload)"
  passes
}

@test "a coordinator passes: 89-coord-watch owns its wait" {
  printf 'stay\ncoordinator\n' > "$FLEET_SHEPHERD_DIR/labels/$S"
  run bash "$CHECK" <<<"$(stop_payload)"
  passes
}

@test "no AGENT_QUEUE_ITEM, an unattended run or a second Stop of the turn passes and reads nothing" {
  AGENT_QUEUE_ITEM='' run bash "$CHECK" <<<"$(stop_payload)"
  passes
  CLAUDE_CODE_SESSION_ATTENDED=0 run bash "$CHECK" <<<"$(stop_payload)"
  passes
  run bash "$CHECK" <<<"$(stop_payload "$S" true)"
  passes
  [ ! -s "$CALLS" ]
}

@test "an unknown item or a broken queue passes" {
  AGENT_QUEUE_ITEM=gone run bash "$CHECK" <<<"$(stop_payload)"
  passes
  AGENT_QUEUE_BIN=/nonexistent run bash "$CHECK" <<<"$(stop_payload)"
  passes
}

# The post phase end to end: pre-stop-checks.sh runs a stop-post.d holding whichever *-item-open.sh this
# tree has, so the case reads the block the model gets, and hook.item-open.MODE report turns it into a log line.
@test "pre-stop-checks prints the block for a running item left open, and MODE report logs it instead" {
  local hd="$SANDBOX/hooks" s
  mkdir -p "$hd/stop-checks.d" "$hd/stop-post.d" "$HOME/.config/shared-hooks" "$HOME/.local/lib"
  cp "$REPO_ROOT/.claude/hooks/pre-stop-checks.sh" "$hd/"
  for s in "$REPO_ROOT"/.claude/hooks/stop-post.d/*-item-open.sh; do [ ! -e "$s" ] || ln -s "$s" "$hd/stop-post.d/"; done
  # The hook sources these by their stowed $HOME paths.
  cp "$REPO_ROOT/.config/shared-hooks/"{project-name.sh,stop-session-changes.py} "$HOME/.config/shared-hooks/"
  cp "$REPO_ROOT/.local/lib/settings.sh" "$HOME/.local/lib/"
  ln -s "$REPO_ROOT/.local/lib/agent-store.sh" "$HOME/.local/lib/agent-store.sh"
  export SETTINGS_HOOK_REPORT="$SANDBOX/hook-report.jsonl"
  cd "$SANDBOX"
  run --separate-stderr bash "$hd/pre-stop-checks.sh" <<<"$(stop_payload)"
  assert_success
  [ "$(jq -r .decision <<<"$output")" = block ]
  [[ "$(jq -r .reason <<<"$output")" == "item-open: your queue item item-1 still reads running"* ]]
  printf 'hook.item-open.MODE|report|0||t\n' > "$SETTINGS_OVERRIDES"
  run --separate-stderr bash "$hd/pre-stop-checks.sh" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  grep -q 'item-open' "$SETTINGS_HOOK_REPORT"
}
