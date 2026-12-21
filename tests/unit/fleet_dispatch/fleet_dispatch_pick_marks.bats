#!/usr/bin/env bats

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  source_untraced "$REPO_ROOT/.local/src/fleet-dispatch/lib/queue.sh"
  unset EPOCHREALTIME
  EPOCHREALTIME=10.000000
  pick_marks='' pick_attempt=1 pick_t=10000000
}

@test "pick marks retain subsecond durations and clamp a backward clock" {
  EPOCHREALTIME=10.125000
  round_pick_mark acct
  EPOCHREALTIME=10.375000
  round_pick_mark gate
  EPOCHREALTIME=10.300000
  round_pick_mark pick_item
  assert_equal "$(jq -c 'map(.us)' <<<"[$pick_marks]")" '[125000,250000,0]'
  assert_equal "$(jq -c 'map(.part)' <<<"[$pick_marks]")" '["acct","gate","pick_item"]'
}

@test "round marks keep every attempt including a preparation hold and reset on the next round" {
  scratch_mktemp() { mktemp "$@" "$SANDBOX/pick.XXXXXX"; }
  kick_yields() { return 1; }
  acct_rows() { echo '{}'; }
  gate() { :; }
  pick_item() { PICKED=$(head -1 <<<"$1"); EPOCHREALTIME=$(( ${EPOCHREALTIME%%.*} + 1 )).000000; }
  start_item_prep() {
    EPOCHREALTIME=$(( ${EPOCHREALTIME%%.*} + 2 )).000000
    [ "$1" != '{"slug":"held"}' ] || return 5
    r_host[$2]='' r_harness[$2]=claude r_acct[$2]=''
  }
  start_units() { :; }
  local items=$'{"slug":"held"}\n{"slug":"one"}\n{"slug":"two"}' n=0 room=2 why room_reads=''
  local -a r_it r_host r_slug r_harness r_floor r_verdict r_acct r_model
  start_round_pick || fail "round pick failed"
  assert_equal "${#r_it[@]}" 2
  assert_equal "$(jq -c '[.[] | select(.part == "start_item_prep") | [.attempt,.us]]' <<<"[$pick_marks]")" '[[1,2000000],[2,2000000],[3,2000000]]'
  assert_equal "$(jq '[.[] | select(.part == "pick_item") | .us] | add' <<<"[$pick_marks]")" 3000000
  items='{"slug":"next"}'
  start_round_pick || fail "round pick failed"
  assert_equal "$(jq '[.[] | select(.part == "acct")] | length' <<<"[$pick_marks]")" 1
}

@test "round summary passes original launch indices after a slot hold leaves a gap" {
  dispatch_store() { cat > "$SANDBOX/round-rows"; printf '%s\n' "$@" > "$SANDBOX/round-args"; echo 'round steps: summary'; }
  say() { echo "$1"; }
  local -a r_it=([0]=one [2]=three) r_slug=([0]=one [2]=three) r_host=([0]='' [2]=worker)
  local -A pull=([worker]=three) rs=([push_before]=1 [launches]=2 [finish]=3 [push_after]=4 [pull]=5)
  local d="$SANDBOX/launch" rd_pick=9 KICK_SERVING=1 ROUND_STEPS_KEEP=2000 ROUND_STEPS_LOG="$SANDBOX/rounds.jsonl"
  run round_steps_say
  assert_success
  assert_output 'round steps: summary'
  assert_equal "$(cat "$SANDBOX/round-rows")" $'0\tone\tlocal\n2\tthree\tworker'
  run cat "$SANDBOX/round-args"
  assert_output --partial $'--phases\n9 1 2 3 4 5'
  assert_output --partial $'--nested\ntrue'
}
