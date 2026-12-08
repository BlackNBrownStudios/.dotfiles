#!/usr/bin/env bats
# agentctl-inbox-triage file_routed: the board's daily quota (intake.daily_cap)
# holds a line in its inbox and never sends it to improvements.md; an evidence-gate refusal with room
# left still does (ar-6777). Sourced with notes stubbed, so it runs without a built notes; the whole
# sweep against a real notes is tests/integ/inbox_triage/*.bats. The last cases are the watcher waiting on the runners hold and on its stage's.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  say() { :; }
  left() { printf '%s\n' "$3" >>"$LOG/left"; }
  improve_line() { printf '%s\n' "$5" >>"$LOG/improve"; }
  file_line() { printf '%s\n' "$*" >>"$LOG/filed"; return 6; }
  notes() { [ "$1 $2" = "ingest cap" ] && printf '%s\n' "$CAP_JSON"; return 0; }
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":0,"refused":0}'
}

@test "a line the board's daily cap refuses is held in its inbox, never sent to improvements (ar-6777)" {
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":5,"refused":1}'
  file_routed inbox 'fix(x): a session line #agent' 'fix(x): a session line #agent' scratch '' 0 --lane agent || true
  [ ! -e "$LOG/improve" ] || fail "sent to improvements: $(cat "$LOG/improve")"
  run cat "$LOG/left"
  assert_output --regexp '^held: cap scratch: no room today for 1 '
}

@test "an exit 6 while the board has room is the evidence gate's refusal and goes to improvements (negative control)" {
  file_routed inbox 'fix(x): a session line #agent' 'fix(x): a session line #agent' scratch '' 0 --lane agent || true
  run cat "$LOG/improve"
  assert_output --partial 'intake gate: no evidenced fault'
  [ ! -e "$LOG/left" ] || fail "held with room left: $(cat "$LOG/left")"
}

# The sweep skips a line the cap held while its board has no room, so no pass counted it: night
# sweeps reported `left 0, held 0` over 30 held lines (ar-8223).
@test "a line the cap held earlier still counts held while the board has no room, once, and not once it has room (ar-8223)" {
  RECORD="$LOG/ingest.jsonl"
  printf '%s\n' \
    '{"ts":"2026-11-29T01:00:00-08:00","action":"left","from":"scratch","why":"held: cap scratch: no room today for 1 new agent rows (intake.daily_cap)","text":"fix(x): one #agent"}' \
    '{"ts":"2026-11-29T01:00:01-08:00","action":"left","from":"scratch","why":"held: cap scratch: no room today for 1 new agent rows (intake.daily_cap)","text":"fix(x): two #agent"}' \
    '{"ts":"2026-11-29T01:00:02-08:00","action":"left","from":"scratch","why":"no new row","text":"fix(x): three #agent"}' >"$RECORD"
  lines='[{"from":"scratch","text":"fix(x): one #agent"},{"from":"scratch","text":"fix(x): two #agent"},{"from":"scratch","text":"fix(x): three #agent"}]'
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":5,"refused":1}'
  cap_load
  rec="$(record_seen "$BATS_TEST_DIRNAME/../../.local/bin/agentctl-inbox-triage")"
  [ "$(jq -c '.held | keys | length' <<<"$rec")" = 2 ] || fail "held map: $rec"
  held_waiting "$lines" "$(jq -c .held <<<"$rec")"
  held_waiting "$lines" "$(jq -c .held <<<"$rec")"   # a second pass finds the same lines
  [ "$HELD" = 2 ] || fail "held $HELD, want 2"
  # Room opens: the lines are asked again, so none is held.
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":0,"refused":0}'
  cap_load; HELD=0; HELD_LINES=()
  rec="$(record_seen "$BATS_TEST_DIRNAME/../../.local/bin/agentctl-inbox-triage")"
  held_waiting "$lines" "$(jq -c .held <<<"$rec")"
  [ "$HELD" = 0 ] || fail "held $HELD with room"
}

@test "agent_new: the person's want and a dup file no new row the cap counts; a machine channel (outbox, ask) is no one's want and does (ar-6692)" {
  agent_new 'fix(x): a line #agent' --want human && fail "the person's want counted"
  agent_new 'fix(x): a line #agent' --dup sc-1 && fail "a dup counted"
  agent_new 'fix(x): a line #agent' --want outbox || fail "an outbox want did not count"
  agent_new 'fix(x): a line #agent' --want ask || fail "an ask want did not count"
  agent_new 'fix(x): a line' --want outbox && fail "a human-lane line counted"
  return 0
}

@test "a line the outbox filed is held by the cap like any machine row (ar-6692)" {
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":5,"refused":1}'
  file_routed outbox 'fix(x): a line #agent' 'fix(x): a line #agent' scratch '' 0 --lane agent --want outbox || true
  run cat "$LOG/left"
  assert_output --regexp '^held: cap scratch: no room today for 1 '
}

@test "a queue session's plan phase or story row is work already on the board: the cap holds none (ar-7103)" {
  file_line() { printf '%s\n' "$*" >>"$LOG/filed"; FILED_ROWS=1; return 0; }
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":5,"refused":1}'
  cap_load   # a sweep reads the board's room once, before its first line
  for o in plan agent-queue; do
    file_routed outbox "fix(x): phase #from/q1 #origin/$o #agent" "fix(x): phase #origin/$o #agent" scratch '' 0 --lane agent --want outbox
  done
  [ ! -e "$LOG/left" ] || fail "held: $(cat "$LOG/left")"
  run grep -c . "$LOG/filed"
  assert_output 2
  # NEGATIVE CONTROL: another origin, or one only spelled like it, is new work the cap holds.
  file_routed outbox 'fix(x): a line #origin/planned #agent' 'fix(x): a line #origin/planned #agent' scratch '' 0 --lane agent --want outbox || true
  run cat "$LOG/left"
  assert_output --regexp '^held: cap scratch: no room today for 1 '
}

@test "a session's fault happening now (#why/ at urgent) goes to notes on a full day; a #why/ at high is held (ar-7823)" {
  file_line() { printf '%s\n' "$*" >>"$LOG/filed"; FILED_ROWS=1; return 0; }
  CAP_JSON='{"date":"2026-11-30","project":"scratch","cap":5,"admitted":5,"refused":1}'
  cap_load
  file_routed outbox 'fix(x): the board is down #urgent #why/outage #agent' 'fix(x): the board is down #urgent #why/outage #agent' scratch '' 0 --lane agent --want outbox
  [ ! -e "$LOG/left" ] || fail "held: $(cat "$LOG/left")"
  run cat "$LOG/filed"
  assert_output --partial 'the board is down'
  # NEGATIVE CONTROLS: a #why/ at high, a verify pass's quick-fault (urgent in the list, refused by
  # notes on a new row), and an urgent tag with no reason, wait for room.
  for t in 'fix(x): main is red #high #why/red-main #agent' 'fix(x): a slip #urgent #why/quick-fault #agent' 'fix(x): a line #urgent #agent'; do
    rm -f "$LOG/left"
    file_routed outbox "$t" "$t" scratch '' 0 --lane agent --want outbox || true
    run cat "$LOG/left"
    assert_output --regexp '^held: cap scratch: no room today for 1 '
  done
  # A split is new work only when each row is urgent: one plain row holds both.
  rm -f "$LOG/left"
  file_routed outbox 'two faults' 'two faults' scratch '' 2 'fix(x): down #why/outage #agent' 'fix(y): tidy #agent' --lane agent --want outbox || true
  run cat "$LOG/left"
  assert_output --regexp '^held: cap scratch: no room today for 2 '
}

@test "the planner's cap check plans a fault happening now on a full board; a plain line waits (ar-7823)" {
  run bash -c '
    . "$1"
    notes() { [ "$1 $2" = "ingest cap" ] && printf "%s\n" "{\"project\":\"scratch\",\"cap\":5,\"admitted\":5}"; return 0; }
    BACKFILL=0; cap_load
    line() { jq -cn --arg t "$1" "{project: \"scratch\", lane: \"agent\", requested: false, text: \$t}"; }
    cap_blocked "$(line "the board is down #why/outage.")" && echo "urgent blocked"
    cap_blocked "$(line "the menu lags")" || echo "plain passed"
    echo done' _ "$REPO_ROOT/.local/bin/agentctl-inbox-plan"
  assert_success
  assert_output --partial done
  refute_output --partial 'urgent blocked'
  refute_output --partial 'plain passed'
}

@test "an urgent line is held like any other once notes-cap-urgent is off, as notes holds it" {
  jq '.exemptions |= map(if .id == "notes-cap-urgent" then .active = false else . end)' \
    "$AGENT_ADMISSION_FILE" >"$LOG/admission.json"
  AGENT_ADMISSION_FILE="$LOG/admission.json" _ADMISSION_LOADED=''
  urgent_rows 'fix(x): the board is down #why/outage #agent' && fail "an urgent line passed with its row off"
  return 0
}

@test "a carried plan phase counts as new work once its notes-cap-plan row is off, as notes counts it" {
  jq '.exemptions |= map(if .id == "notes-cap-plan" then .active = false else . end)' \
    "$AGENT_ADMISSION_FILE" >"$LOG/admission.json"
  AGENT_ADMISSION_FILE="$LOG/admission.json" _ADMISSION_LOADED=''
  agent_new 'fix(x): phase #origin/plan #agent' --want outbox || fail "a phase with its row off did not count"
  agent_new 'fix(x): story #origin/agent-queue #agent' --want outbox && fail "a story row with its row on counted"
  return 0
}

# Sourced under the script's set -u, so a state path its libs read and it no longer sets is an unbound exit.
@test "the triage cache and intake records resolve under the agentctl state dir" {
  run triage_cache link scratch
  assert_success
  assert_output "$(proof_state_dir)/inbox-triage/link-scratch.jsonl"
}

# The watcher is persistent, so agentctl@.service's hold check never stops it: it reads the runners hold
# itself. A hold's until announces nothing, so the wait ends there; a hold with no until waits on its release.
@test "a watched sweep waits while a runners hold stands, waking at its until; free, it sweeps (negative control)" {
  pass() { echo ran >>"$LOG/pass"; }
  flag_state() { :; }
  WATCH=1 DRY=1 WAIT=0
  sandbox_hold_runners --until '+1 hour'
  watch_sweep
  [ ! -e "$LOG/pass" ] || fail "swept under the runners hold"
  [ "$WAIT" -gt 3500 ] && [ "$WAIT" -le 3600 ] || fail "WAIT=$WAIT, not the hold's until"
  sandbox_release_runners
  sandbox_hold_runners
  watch_sweep
  [ ! -e "$LOG/pass" ] || fail "swept under the runners hold"
  assert_equal "$WAIT" 0
  sandbox_release_runners
  "$REPO_ROOT/.local/bin/agent-hold" set "$RUNNERS_HOLD_HOST" --by test "reboot" >/dev/null
  watch_sweep
  [ ! -e "$LOG/pass" ] || fail "swept under this machine's runners hold"
  "$REPO_ROOT/.local/bin/agent-hold" release "$RUNNERS_HOLD_HOST" >/dev/null
  watch_sweep
  [ -e "$LOG/pass" ] || fail "no sweep with the hold free"
}

# The intake stage's hold is the watcher's own switch (ar-7723): the unit's stage check skips only oneshots,
# so the persistent watcher reads it here, and its file wakes the watch when the human releases it.
@test "a watched sweep waits while its stage's hold stands; a hold on another stage does not stop it (negative control)" {
  pass() { echo ran >>"$LOG/pass"; }
  flag_state() { :; }
  WATCH=1 DRY=1 WAIT=0
  local hold="$REPO_ROOT/.local/bin/agent-hold"
  "$hold" set intake --by test --until '+2 hours' "closed" >/dev/null
  watch_sweep
  [ ! -e "$LOG/pass" ] || fail "swept under the intake hold"
  [ "$WAIT" -gt 7100 ] && [ "$WAIT" -le 7200 ] || fail "WAIT=$WAIT, not the hold's until"
  assert_regex "$(watch_include)" '\|intake\)\$$'
  "$hold" release intake >/dev/null
  "$hold" set dispatch --by test "paused" >/dev/null
  watch_sweep
  [ -e "$LOG/pass" ] || fail "no sweep with only another stage held"
  assert_equal "$WAIT" 0
}

@test "a stage switch that cannot be read holds the sweep and fails it, so the retry backoff runs it again" {
  pass() { echo ran >>"$LOG/pass"; }
  flag_state() { :; }
  WATCH=1 DRY=1 WAIT=0
  AGENT_FLOW_FILE="$BATS_TEST_TMPDIR/missing.json" watch_sweep || :  # errexit off inside, as the watch loop runs it
  [ ! -e "$LOG/pass" ] || fail "swept with the switch unread"
  assert_equal "$WAIT" "$INBOX_RETRY_S"
}
