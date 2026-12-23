#!/usr/bin/env bats
# agentctl-inbox-triage sweep: a pass whose jq fails reports FAILED with why, so two in a row page through
# agentctl liveness (bad_streak), instead of NOOP with filed 0. On 2026-12-07 a jq that did not start
# (`Argument list too long`) fed its loops nothing, and every razer pass read as NOOP for hours (ar-8323).
# Sourced with notes, the board and the router stubbed, as inbox_triage_join.bats; proof_report is real.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  HERE="$BATS_TEST_TMPDIR/bin"; mkdir -p "$HERE"
  printf '#!/bin/sh\nexit 0\n' >"$HERE/agentctl-inbox-plan"; chmod +x "$HERE/agentctl-inbox-plan"
  DRY=0 APPLY=0 WATCH=0 ONLY=""
  say() { printf '%s\n' "$*" >&2; }
  note() { :; }
  chain_event() { :; }
  agentctl() { :; }
  split_waiting() { :; }
  budget_batch() { echo 40; }
  read_board() { BOARD='{"projects":[{"project":"scratch","inbox":1}],"rows":[]}'; }
  notes() { [ "$1 $2" = "outbox list" ] && echo '[{"raw": "- ask", "text": "#ask why is it red", "look": "ask", "question": "why is it red"}]'; return 0; }
  project_inbox() { jq -cn '[]'; }
  ask_line() { :; }
  route() { :; }
  STATE="$AGENTCTL_STATE_DIR/$NAME"
}

# jq_fails <filter part>: a jq whose program holds <filter part> does not start, as on razer.
jq_fails() {
  JQ_FAIL="$1"
  jq() {
    case "$*" in *"$JQ_FAIL"*) echo "agentctl-inbox-triage: line 1: /usr/bin/jq: Argument list too long" >&2; return 126 ;; esac
    command jq "$@"
  }
}

# pages: agentctl liveness's own test of a bad verdict (cmd_liveness: STALLED or FAILED that
# _outcome_standing holds, skips.sh, at agentctl's LIVENESS_BAD_STREAK).
pages() {
  local STATE_DIR="$AGENTCTL_STATE_DIR" LIVENESS_BAD_STREAK
  LIVENESS_BAD_STREAK="$(sed -n 's/^LIVENESS_BAD_STREAK=//p' "$REPO_ROOT/.local/bin/agentctl")"
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/src/agentctl/skips.sh"
  case "$(cat "$STATE/last-outcome")" in STALLED|FAILED) _outcome_standing "$NAME" ;; *) return 1 ;; esac
}

@test "a jq that fails in a loop's feed fails the sweep with why, and the second such sweep pages" {
  jq_fails '.look, '
  run sweep
  assert_failure
  assert_output --partial 'the outbox questions did not read'
  assert_equal "$(cat "$STATE/last-outcome")" FAILED
  run tail -n 1 "$STATE/activity.log"
  assert_output --partial 'outcome=FAILED'
  assert_output --partial 'why: the outbox questions did not read'
  run pages
  assert_failure   # one bad pass does not page yet
  run sweep
  assert_equal "$(cat "$STATE/bad_streak")" 2
  run pages
  assert_success
}

@test "each loop's feed that fails fails the sweep, naming what did not read" {
  local -A feeds=(
    ['.look, ']='the outbox questions'
    ['"outbox\t" + (.value.text']='the outbox validate lines'
    ['.project, "\u001f"']='the #p: tagged outbox lines'
    ['test($session)']='the outbox lines naming asks'
    ['capture($re).id), "\u001f"']='the outbox answers'
    ['.inbox > 0']="the board's inbox counts"
    ['select(.from != "outbox"']='the lines naming a row'
    ['.value.from, "\u001f", .value.raw']='the validate lines'
    ['select(.typed and']='the typed lines'
  )
  local part
  for part in "${!feeds[@]}"; do
    jq_fails "$part"
    run sweep
    assert_failure
    assert_output --partial "${feeds[$part]} did not read"
  done
}

@test "route fails when its lines do not read, or the model's answers do not" {
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/src/inbox-triage/lib/route.sh"   # the real route, over setup's stub
  ask() { :; }; answered() { :; }; epics_open() { :; }; similar_rows() { :; }; systems_of() { :; }
  local take='[{"from": "outbox", "raw": "- a", "text": "a line"}]'
  jq_fails '.raw, "\u0000"'
  run route "$take" '{"projects":[]}' '{"n": 1, "action": "skip"}'
  assert_failure
  assert_output --partial 'the lines to route did not read'
  jq_fails "$ANSWER_JQ"
  run route "$take" '{"projects":[]}' '{"n": 1, "action": "skip"}'
  assert_failure
  assert_output --partial "the model's answers did not read"
}

@test "a sweep json that a jq left empty fails the batch read instead of reading as nothing to do" {
  leave_row_refs() { ROWREF_REST=""; }
  run sweep
  assert_failure
  assert_output --partial "the sweep's batch did not read"
  assert_equal "$(cat "$STATE/last-outcome")" FAILED
}

@test "the same sweep with jq working reports NOOP and no bad streak (negative control)" {
  run sweep
  assert_success
  assert_equal "$(cat "$STATE/last-outcome")" NOOP
  [ ! -e "$STATE/bad_streak" ]
  run pages
  assert_failure
}

# The --backlog passes and the intake replay (ar-8507): each jq read of a batch, an answer or a cache goes through
# jq_feed or jq_into, so a jq that does not start fails the batch (or the pass) with what did not read, never reads as no rows.

backlog_stubs() {
  ask() { :; }; answered() { :; }; reason_levels() { echo '{}'; }
  systems_of() { :; }; epics_of() { :; }; link_row() { :; }
  INBOX_STATE="$BATS_TEST_TMPDIR/istate"; mkdir -p "$INBOX_STATE/inbox-triage"
  OUT=$'INBOX-TRIAGE-START\n{"n": 1}\nINBOX-TRIAGE-END'
  BATCH='[{"id": "ar-1", "line": 1, "text": "a row", "raw": "- a row", "priority": "high", "state": "open", "untriaged": false}]'
}

@test "priority_batch fails, saying what did not read, for each jq of its batch and of the model's answers" {
  backlog_stubs
  local part
  for part in '.[] | .id // "line' '(if .id == null then .raw else "" end)' 'if .untriaged then "" else .priority end' '.prio_why // ""' '.[] | .state' 'to_entries[]' "$PRIORITY_JQ"; do
    jq_fails "$part"
    run priority_batch p agent "$BATCH"
    assert_failure
    assert_output --partial 'did not read'
  done
}

@test "link_batch fails, saying what did not read, for each jq of its batch and of the model's answers" {
  backlog_stubs
  local part
  for part in '.[] | .raw, "\u0000"' 'to_entries[] | "\(.key + 1). [' "$LINK_JQ"; do
    jq_fails "$part"
    run link_batch p agent "$BATCH" '[]' ''
    assert_failure
    assert_output --partial 'did not read'
  done
}

@test "lane_batches fails, saying what did not read, for its projects and each project's rows and batch" {
  backlog_stubs
  batch_fn() { :; }
  local rows='[{"project": "p", "owner": "agent", "line": 1}]' part
  for part in 'group_by([.project, .owner])' 'sort_by(.line)' '.[$o[0]:$o[0] + $m[0]]'; do
    jq_fails "$part"
    run lane_batches batch_fn "$rows"
    assert_failure
    assert_output --partial 'did not read'
  done
}

@test "link_pass fails, saying what did not read, for its projects and the cached answers it replays" {
  backlog_stubs
  read_board() { BOARD='{"projects": [], "rows": [{"project": "p", "owner": "agent", "id": "ar-1", "state": "open", "type": "fix", "tags": [], "raw": "- a row", "line": 1}]}'; }
  epics_open() { echo '[]'; }
  project-stage-check() { echo "sys"; }
  agentctl() { :; }
  printf '%s\n' '{"owner": "agent", "raw": "- a row", "system": "s", "of": "o", "epic": "e"}' >"$(link_cache p)"
  jq_fails 'group_by(.project) | sort_by(-length)'
  run link_pass
  assert_failure
  assert_output --partial "the link rows' projects did not read"
  jq_fails 'fromjson?'
  run link_pass
  assert_failure
  assert_output --partial "p's cached link answers did not read"
  jq_fails '[.owner, .raw, .system, .of, .epic]'
  run link_pass
  assert_failure
  assert_output --partial "p's cached link answers did not read"
  # a pass that did not read counts a refusal, so answers_done keeps the answer cache
  jq_fails '.[$o[0]:$o[0] + $m[0]]'
  rm -f -- "$(link_cache p)"; FAILED=0; failed_before=0
  link_pass || true
  [ "$FAILED" -gt "$failed_before" ]
}

@test "route_ask fails when the projects it lists systems for do not read" {
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/src/inbox-triage/lib/route.sh"
  backlog_stubs
  row_types() { echo task; }; shared_repos() { :; }; unattended_projects() { :; }; epics_open() { :; }; similar_rows() { :; }
  jq_fails 'then [.projects[].project]'
  run route_ask '[{"from": "outbox", "raw": "- a", "text": "a line"}]' '{"projects": [{"project": "p", "profile": "x"}], "rows": []}'
  assert_failure
  assert_output --partial 'the projects to list systems for did not read'
}

@test "intake_kept fails when its sources or a cache do not read, and intake_prune then keeps the cache" {
  backlog_stubs
  local waiting='[{"from": "outbox", "raw": "- a", "text": "a"}]' cache
  cache="$(intake_cache outbox)"
  printf '%s\n' '{"raw": "- a", "hash": "h", "answer": {"action": "skip"}}' >"$cache"
  jq_fails '[.[].from] | unique[]'
  run intake_kept "$waiting"
  assert_failure
  assert_output --partial "the lines' sources did not read"
  jq_fails 'fromjson? | select($live'
  run intake_kept "$waiting"
  assert_failure
  assert_output --partial "outbox's kept answers did not read"
  intake_live() { echo "$waiting"; }
  run intake_prune
  assert_failure
  [ -s "$cache" ]   # a failed read never reads as no answers kept, which would delete the cache
}
