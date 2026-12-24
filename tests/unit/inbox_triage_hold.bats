#!/usr/bin/env bats
# agentctl-inbox-triage file_routed: an exit 6 the evidence gate did not write is the board's own refusal
# (a paused board), which leaves an admitted line in its inbox and never sends it to improvements.md; a
# gate refusal does (ar-6777). No triage code reads the daily cap (P2 of the plan to remove it, ar-8271):
# notes refuses, triage records why. Sourced with notes stubbed, so it runs without a built notes; the
# whole sweep against a real notes is tests/integ/inbox_triage/*.bats. The last cases are the watcher
# waiting on the runners hold, and running with an intake hold set, which no reader checks.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  say() { :; }
  left() { printf '%s\n' "$3" >>"$LOG/left"; }
  improve_line() { printf '%s\n' "$5" >>"$LOG/improve"; }
  file_line() { printf '%s\n' "$*" >>"$LOG/filed"; return 6; }
  notes() { return 0; }
  PAUSE_WHY="scratch is paused for intake (#intake/paused on its project page), so nothing was added"
}

@test "a line a paused board refuses is left in its inbox as paused, never sent to improvements (ar-6777)" {
  file_line() { FILE_GATE_WHY="$PAUSE_WHY"; return 6; }
  run file_routed inbox 'fix(x): a session line #agent' 'fix(x): a session line #agent' scratch '' 0 --owner agent
  assert_failure 2
  [ ! -e "$LOG/improve" ] || fail "sent to improvements: $(cat "$LOG/improve")"
  run cat "$LOG/left"
  assert_output --regexp '^paused: scratch: scratch is paused for intake'
}

@test "any other exit 6 not in the gate's words is the board's refusal, left with its words; no cap is read" {
  file_line() { FILE_GATE_WHY="scratch has no room for a new agent row"; return 6; }
  notes() { echo "notes $*" >>"$LOG/notes"; return 0; }
  run file_routed outbox 'fix(x): a line #agent' 'fix(x): a line #agent' scratch '' 0 --owner agent --want outbox
  assert_failure 2
  [ ! -e "$LOG/improve" ] || fail "sent to improvements: $(cat "$LOG/improve")"
  run cat "$LOG/left"
  assert_output --regexp '^the board refused it: scratch has no room for a new '
  [ ! -e "$LOG/notes" ] || fail "triage asked notes before filing: $(cat "$LOG/notes")"
}

@test "an exit 6 in the gate's words goes to improvements (negative control)" {
  file_line() { FILE_GATE_WHY="scratch takes a session's row only as an evidenced fault at urgent or high"; return 6; }
  file_routed inbox 'fix(x): a session line #agent' 'fix(x): a session line #agent' scratch '' 0 --owner agent || true
  run cat "$LOG/improve"
  assert_output --partial 'intake gate: no evidenced fault'
  [ ! -e "$LOG/left" ] || fail "left, though the gate refused it: $(cat "$LOG/left")"
}

@test "a session line the gate and improve both refuse is dropped; one too big for a row stays for its shaping session (ar-10738)" {
  file_line() { FILE_GATE_WHY="scratch takes a session's row only as an evidenced fault at urgent or high"; return 6; }
  notes() { [ "$1" != improve ] || return 3; }
  drop_session() { printf '%s\n' "$3" >>"$LOG/dropped"; }
  for t in 'fix(x): fails 3 of 20 #from/ar-1' 'fix(x): fails 4 of 20 #size/L #from/ar-1' 'fix(x): fails 5 of 20 #agent'; do
    file_routed inbox "$t" "$t" scratch '' 0 --owner agent || true
  done
  run cat "$LOG/dropped"
  assert_output 'fix(x): fails 3 of 20 #from/ar-1'
}

@test "every line reaches notes and an epic is made for its rows; no count holds either back (the human, 2026-12-08)" {
  file_line() { printf '%s\n' "$*" >>"$LOG/filed"; return 0; }
  for t in 'fix(x): the board is down #urgent #why/outage #agent' 'chore(x): tidy #agent' 'fix(x): phase #origin/plan #agent'; do
    file_routed outbox "$t" "$t" scratch '' 0 --owner agent --want outbox
  done
  [ ! -e "$LOG/left" ] || fail "left before notes ran: $(cat "$LOG/left")"
  run grep -c . "$LOG/filed"
  assert_output 3
  epic_new() { echo made >>"$LOG/epic"; echo sc-9; }
  EPIC_TWIN=""
  file_routed outbox 'two faults' 'two faults' scratch 'feat(x): an epic' 2 'fix(x): down #why/outage #agent' 'fix(y): tidy #agent' --owner agent --want outbox
  [ -e "$LOG/epic" ] || fail "no epic was made"
}

# A paused line waits while its board stays paused and is asked again once it reopens; one the board
# refused in other words waits out its day; a line left for another reason, or one notes refused, is
# asked again once the scripts change (ar-8223 counted the cap's held lines here; ar-10096 the refused).
@test "record_seen keeps a paused line seen only while its board is paused, a board-refused one only on its day, and a notes refusal until the scripts change" {
  RECORD="$LOG/ingest.jsonl"
  printf '%s\n' \
    '{"ts":"2026-11-29T01:00:00-08:00","action":"left","from":"scratch","why":"paused: scratch: scratch is paused for intake","text":"fix(x): one #agent"}' \
    '{"ts":"2026-11-29T01:00:01-08:00","action":"left","from":"scratch","why":"held: cap scratch: no room today for 1 new agent rows past the gate","text":"fix(x): two #agent"}' \
    '{"ts":"2099-01-01T00:00:00-08:00","action":"left","from":"scratch","why":"no new row","text":"fix(x): three #agent"}' \
    '{"ts":"2099-01-02T23:00:00-08:00","action":"left","from":"scratch","why":"the board refused it: scratch is full","text":"fix(x): four #agent"}' \
    '{"ts":"2026-11-29T01:00:02-08:00","action":"refused","from":"scratch","why":"Error: #why/red-main is a #high reason, but the row is #normal","text":"fix(x): five #agent"}' \
    '{"ts":"2099-01-01T00:00:01-08:00","action":"refused","from":"scratch","why":"Error: not type(area): title","text":"fix(x): six #agent"}' >"$RECORD"
  script="$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  PAUSED=$'other\nscratch' TODAY=2099-01-02
  rec="$(record_seen "$script")"
  assert_equal "$(jq -c '.seen | keys' <<<"$rec")" '["scratch\tfix(x): four #agent","scratch\tfix(x): one #agent","scratch\tfix(x): six #agent","scratch\tfix(x): three #agent"]'
  PAUSED="other" TODAY=2099-01-03
  rec="$(record_seen "$script")"
  assert_equal "$(jq -c '.seen | keys' <<<"$rec")" '["scratch\tfix(x): six #agent","scratch\tfix(x): three #agent"]'
}

# An unfiled (was <id>) line left while its project's dispatch is off waits while the switch
# holds, and is asked again once it is on (rowref.sh, plan show-me-all-347-keen-karp).
@test "record_seen keeps an unfiled line seen only while its project's dispatch reads off" {
  RECORD="$LOG/ingest.jsonl"
  printf '%s\n' '{"ts":"2026-11-29T01:00:00-08:00","action":"left","from":"scratch","why":"unfiled: scratch: unfiled as sc-7 while scratch'"'"'s dispatch switch reads off","text":"feat(x): one (was sc-7)"}' >"$RECORD"
  script="$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  HELD=$'other\toff\nscratch\toff'
  rec="$(record_seen "$script")"
  assert_equal "$(jq -c '.seen | keys' <<<"$rec")" '["scratch\tfeat(x): one (was sc-7)"]'
  HELD=$'other\toff'
  rec="$(record_seen "$script")"
  assert_equal "$(jq -c '.seen | keys' <<<"$rec")" '[]'
}

@test "dispatch_off lists the projects whose dispatch switch reads off, with the word" {
  notes() { [ "$1 $2" = "projects --switches" ] && printf 'scratch\tdispatch\toff\nother\tdispatch\ton\nfourth\tinbox\toff\n'; }
  run dispatch_off
  assert_success
  assert_output $'scratch\toff'
}

@test "intake_paused lists the boards whose intake switch reads paused" {
  notes() { [ "$1 $2" = "projects --switches" ] && printf 'scratch\tintake\tpaused\nother\tintake\topen\nthird\tinbox\toff\n'; }
  run intake_paused
  assert_success
  assert_output scratch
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

# No intake hold (the human, 2026-12-07: "there should be no intake hold"): an `intake` hold left set stops
# no sweep and wakes none; the runners hold above still does (the negative control is the test before).
@test "a watched sweep runs with an intake hold set, and its watch does not name that hold" {
  pass() { echo ran >>"$LOG/pass"; }
  flag_state() { :; }
  WATCH=1 DRY=1 WAIT=0
  "$REPO_ROOT/.local/bin/agent-hold" set intake --by test --until '+2 hours' "closed" >/dev/null
  watch_sweep
  [ -e "$LOG/pass" ] || fail "no sweep with an intake hold set"
  assert_equal "$WAIT" 0
  refute_regex "$(watch_include)" 'intake'
}
