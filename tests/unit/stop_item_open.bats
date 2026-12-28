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
  # agent-queue show item-1 --json --sid <id>: the item from $ITEM_STATE, $ITEM_SESSIONS, $ITEM_FROM, $ITEM_TAGS, $ITEM_PR,
  # $ITEM_OPEN_PR and $ITEM_REPORT; with $ITEM_UNSEEN set it exits 3 (SHOW_UNSEEN) after printing that copy, an earlier
  # run's, or nothing when it is "bare"; any other slug is unknown (exit 1).
  cat > "$SANDBOX/bin/agent-queue" <<'EOF'
#!/bin/bash
echo "agent-queue $*" >> "$CALLS"
[ "$1 $2" = "show item-1" ] || exit 1
[ "${ITEM_UNSEEN:-}" != bare ] || exit 3
jq -n --arg st "$ITEM_STATE" --arg s "$ITEM_SESSIONS" --arg f "${ITEM_FROM:-}" --arg t "${ITEM_TAGS:-}" --arg p "${ITEM_PR:-}" \
  --arg o "${ITEM_OPEN_PR:-}" --arg r "${ITEM_REPORT:-}" \
  '{slug: "item-1", state: $st, sessions: $s, from: $f, tags: $t} + (if $p != "" then {pr: $p} else {} end)
   + (if $o != "" then {open_pr: $o} else {} end) + (if $r != "" then {report: $r} else {} end)'
[ -z "${ITEM_UNSEEN:-}" ] || exit 3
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
  [[ "$r" == *"agent-ask post --task item-1"*"reap holds the item on that ask"* ]]
  grep -qxF "agent-queue show item-1 --json --sid $S" "$CALLS"
}

@test "an item done, in review or queued passes" {
  local st
  for st in done review queued; do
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

@test "this run's start not yet on this clone or origin (show exits 3) is blocked; the inflight and ask checks still pass it" {
  ITEM_UNSEEN=1 ITEM_STATE=done ITEM_SESSIONS=old-sid run bash "$CHECK" <<<"$(stop_payload)"
  blocks
  ITEM_UNSEEN=bare run bash "$CHECK" <<<"$(stop_payload)"
  blocks
  ask mine pending "$S"
  ITEM_UNSEEN=1 run bash "$CHECK" <<<"$(stop_payload)"
  passes
}

@test "a landing-train item whose run's start is not here yet (show exits 3) passes on the earlier copy's from: or tag" {
  ITEM_UNSEEN=1 ITEM_STATE=done ITEM_SESSIONS=old-sid ITEM_FROM=auto:train run bash "$CHECK" <<<"$(stop_payload)"
  passes
  ITEM_UNSEEN=1 ITEM_STATE=done ITEM_SESSIONS=old-sid ITEM_TAGS="ui auto:train" run bash "$CHECK" <<<"$(stop_payload)"
  passes
}

# ar-9019 (2026-12-11): a red reopened the item and dispatch sent the new run into a session still open from the first,
# landed run, so this clone held that run's done copy and the new run's start was on neither clone nor origin yet.
# real_queue: the real agent-queue on a sandbox store holding that done copy; store-sync only logs, and
# origin_running makes its `fresh item-1` the pull of origin's running copy naming this session.
real_queue() {
  sandbox_split_tool agent-queue
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0 AGENT_QUEUE_BIN="$SANDBOX/bin/agent-queue" PATH="$SANDBOX/bin:$PATH"
  unset AGENT_STORE_DIR AGENT_STORE_HOOK AGENT_QUEUE_SID
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review,done/2026-12-11}
  printf 'slug: item-1\nproject: game\nmode: oneshot\npriority: high\nfrom: board:agent-runtime:ar-1\nagent: claude\nqueued: 2026-12-11T04:59:59Z\nsessions: old-sid\nsession: lab:game-agent-1\nstatus: ok\nfinished: 2026-12-11T10:00:00Z\n---\nfix the menu\n' \
    > "$AGENT_QUEUE_DIR/done/2026-12-11/20261211-045959-item-1.md"
  printf '#!/usr/bin/env bash\necho "store-sync $*" >> "%s"\n' "$CALLS" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
}
origin_running() {
  cat >> "$SANDBOX/bin/store-sync" <<STUB
[ "\$1 \${2:-}" = "fresh item-1" ] || exit 0
printf 'slug: item-1\\nproject: game\\nmode: oneshot\\npriority: high\\nfrom: board:agent-runtime:ar-1\\nagent: claude\\nqueued: 2026-12-11T17:50:00Z\\nsessions: $S\\nsession: lab:game-agent-1\\nstarted: 2026-12-11T17:50:34Z\\n---\\nfix the menu again\\n' \\
  > "$AGENT_QUEUE_DIR/running/20261211-175000-item-1.md"
STUB
}

@test "a local done copy of an earlier run with origin's running copy naming this session: show --sid reads origin and the hook blocks" {
  real_queue
  origin_running
  run bash "$CHECK" <<<"$(stop_payload)"
  blocks
  grep -qxF "store-sync fresh item-1" "$CALLS"
}

@test "negative control: origin lacking the run too passes on the done copy, unless the id is the one dispatch started (exit 3 blocks)" {
  real_queue
  run bash "$CHECK" <<<"$(stop_payload)"
  passes
  grep -qxF "store-sync fresh item-1" "$CALLS"
  AGENT_QUEUE_SID="$S" run bash "$CHECK" <<<"$(stop_payload)"
  blocks
}

# ar-9893 (2026-12-18): this session's run landed, then the item was promoted again. show --sid read the
# re-promoted copy, which does not name the session, and exited 3, so the hook blocked a finished session.
@test "a re-promoted queued copy with an older done copy naming this session: show --sid reads the done copy and the hook passes" {
  real_queue
  sed -i "s/^sessions: old-sid$/sessions: old-sid $S/" "$AGENT_QUEUE_DIR/done/2026-12-11/20261211-045959-item-1.md"
  printf 'slug: item-1\nproject: game\nmode: oneshot\npriority: high\nfrom: board:agent-runtime:ar-1\nagent: claude\nqueued: 2026-12-11T17:50:00Z\n---\nfix the menu again\n' \
    > "$AGENT_QUEUE_DIR/queued/20261211-175000-item-1.md"
  export AGENT_QUEUE_SID="$S"
  run --separate-stderr "$AGENT_QUEUE_BIN" show item-1 --json --sid "$S"
  assert_success
  [ "$(jq -r .state <<<"$output")" = done ]
  run bash "$CHECK" <<<"$(stop_payload)"
  passes
  # negative control: with the session off the done copy, the re-promoted copy names no run of it (exit 3 blocks)
  sed -i "s/^sessions: old-sid $S$/sessions: old-sid/" "$AGENT_QUEUE_DIR/done/2026-12-11/20261211-045959-item-1.md"
  run --separate-stderr "$AGENT_QUEUE_BIN" show item-1 --json --sid "$S"
  assert_failure 3
  run bash "$CHECK" <<<"$(stop_payload)"
  blocks
}

# ar-11294 (ar-11269, 2026-12-22): a worker's run returned its item while its own clone still read it queued,
# dispatch's start record not there yet, so the closed copy named no session and the hook blocked the Stop.
unstarted() {
  printf 'slug: item-1\nproject: game\nmode: oneshot\npriority: high\nfrom: shepherd\nagent: claude\nqueued: 2026-12-11T17:50:00Z\n---\nfix the menu again\n' \
    > "$AGENT_QUEUE_DIR/queued/20261211-175000-item-1.md"
  export AGENT_QUEUE_SID="$S" CLAUDE_CODE_SESSION_ID="$S"
}
closed_and_passes() {
  run --separate-stderr "$AGENT_QUEUE_BIN" show item-1 --json --sid "$S"
  assert_success
  [ "$(jq -r '.state + " " + .sessions' <<<"$output")" = "done $S" ]
  run bash "$CHECK" <<<"$(stop_payload)"
  passes
}

@test "an item its own run returns before the start record carries its session: show --sid reads it and the hook passes" {
  real_queue
  unstarted
  run "$AGENT_QUEUE_BIN" return item-1 --why "another item owns it"
  assert_success
  closed_and_passes
}

@test "an item its own run moves to done before the start record carries its session" {
  real_queue
  unstarted
  run "$AGENT_QUEUE_BIN" move item-1 done --status ok --why "nothing to do"
  assert_success
  closed_and_passes
}

@test "negative control: a claude started from the run's pane stamps no session, so the run's own show still exits 3" {
  real_queue
  unstarted
  CLAUDE_CODE_SESSION_ID=child run "$AGENT_QUEUE_BIN" return item-1 --why "another item owns it"
  assert_success
  run --separate-stderr "$AGENT_QUEUE_BIN" show item-1 --json --sid "$S"
  assert_failure 3
  run bash "$CHECK" <<<"$(stop_payload)"
  blocks
}

# The post phase end to end: pre-stop-checks.sh runs a stop-post.d holding whichever *-item-open.sh this
# tree has, so the case reads the block the model gets, and hook.item-open.MODE off skips it.
@test "pre-stop-checks prints the block for a running item left open, and MODE off skips it" {
  local hd="$SANDBOX/hooks" s
  mkdir -p "$hd/stop-checks.d" "$hd/stop-post.d" "$HOME/.config/shared-hooks" "$HOME/.local/lib"
  cp "$REPO_ROOT/.claude/hooks/pre-stop-checks.sh" "$hd/"
  for s in "$REPO_ROOT"/.claude/hooks/stop-post.d/*-item-open.sh; do [ ! -e "$s" ] || ln -s "$s" "$hd/stop-post.d/"; done
  # The hook sources these by their stowed $HOME paths.
  cp "$REPO_ROOT/.config/shared-hooks/stop-session-changes.py" "$HOME/.config/shared-hooks/"
  ln -s "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/"
  ln -s "$REPO_ROOT/.local/lib/agent-store.sh" "$HOME/.local/lib/agent-store.sh"
  cd "$SANDBOX"
  run --separate-stderr bash "$hd/pre-stop-checks.sh" <<<"$(stop_payload)"
  assert_success
  [ "$(jq -r .decision <<<"$output")" = block ]
  [[ "$(jq -r .reason <<<"$output")" == "item-open: your queue item item-1 still reads running"* ]]
  printf 'hook.item-open.MODE|off|0||t\n' > "$SETTINGS_OVERRIDES"
  run --separate-stderr bash "$hd/pre-stop-checks.sh" <<<"$(stop_payload)"
  assert_success
  assert_output ''
}
