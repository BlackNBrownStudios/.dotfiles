#!/usr/bin/env bats
# agentctl-inbox-triage file_routed: a daily quota (the door's allowance, the board's intake_daily_cap)
# holds a line in its inbox and never sends it to improvements.md; an evidence-gate refusal with room
# left still does (ar-6777). Sourced with notes stubbed, so it runs without a built notes; the whole
# sweep against a real notes is tests/integ/inbox_triage/*.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  say() { :; }
  left() { printf '%s\n' "$3" >>"$LOG/left"; }
  improve_line() { printf '%s\n' "$5" >>"$LOG/improve"; }
  file_line() { printf '%s\n' "$*" >>"$LOG/filed"; return 6; }
  notes() { [ "$1 $2" = "ingest cap" ] && printf '%s\n' "$CAP_JSON"; return 0; }
  door_reason() { echo "test allowance 0 a day"; }
  DOOR_NAME=test
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":0,"refused":0}'
}

@test "a line over the door's allowance is held in its inbox, never sent to improvements (ar-6777)" {
  door_held() { return 0; }
  file_routed inbox 'fix(x): a session line #agent' 'fix(x): a session line #agent' scratch '' 0 --lane agent || true
  [ ! -e "$LOG/improve" ] || fail "sent to improvements: $(cat "$LOG/improve")"
  [ ! -e "$LOG/filed" ] || fail "filed past the door: $(cat "$LOG/filed")"
  run cat "$LOG/left"
  assert_output --regexp '^held: door test: '
}

@test "a line the board's daily cap refuses is held in its inbox, never sent to improvements (ar-6777)" {
  door_held() { return 1; }
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":5,"refused":1}'
  file_routed inbox 'fix(x): a session line #agent' 'fix(x): a session line #agent' scratch '' 0 --lane agent || true
  [ ! -e "$LOG/improve" ] || fail "sent to improvements: $(cat "$LOG/improve")"
  run cat "$LOG/left"
  assert_output --regexp '^held: cap scratch: no room today for 1 '
}

@test "an exit 6 while the board has room is the evidence gate's refusal and goes to improvements (negative control)" {
  door_held() { return 1; }
  file_routed inbox 'fix(x): a session line #agent' 'fix(x): a session line #agent' scratch '' 0 --lane agent || true
  run cat "$LOG/improve"
  assert_output --partial 'intake gate: no evidenced fault'
  [ ! -e "$LOG/left" ] || fail "held with room left: $(cat "$LOG/left")"
}

@test "a queue session's plan phase or story row is work already on the board: no quota holds it (ar-7103)" {
  # The real door_held, its door spent: only agent_new can let the line by.
  DOOR_ALLOWANCE=1
  door_room() { echo 0; }
  door_urgent_re() { echo 'no-urgent-reason'; }
  file_line() { printf '%s\n' "$*" >>"$LOG/filed"; return 0; }
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":5,"refused":1}'
  for o in plan agent-queue; do
    file_routed inbox "fix(x): phase #from/q1 #origin/$o #agent" "fix(x): phase #origin/$o" scratch '' 0 --lane agent
  done
  [ ! -e "$LOG/left" ] || fail "held: $(cat "$LOG/left")"
  run grep -c . "$LOG/filed"
  assert_output 2
  # NEGATIVE CONTROL: another origin, or one only spelled like it, is new work the cap holds.
  file_routed inbox 'fix(x): a line #origin/planned #agent' 'fix(x): a line #origin/planned' scratch '' 0 --lane agent || true
  run cat "$LOG/left"
  assert_output --regexp '^held: (door|cap) '
}
