#!/usr/bin/env bats
# lib/human-ask.sh: the one home of "did the human ask for this", read by agent-queue and fleet-dispatch.
# The item tests are written twice, in jq (dispatch) and in shell (agent-queue's cancel guard), so the first
# test holds the two to one truth table; the rest pin each predicate. The caller questions are lib/caller.sh's
# (tests/unit/caller_lib.bats).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LIB="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)/.local/lib/human-ask.sh"
}

TAGS=("" "requested" "#requested" "a requested b" "unrequested" "#requestedx" "red")

# agree <lib> -> each tags answered the same by shell requested_tag and the jq `requested` def (human_work
# is from human or requested_tag); prints each difference.
agree() {
  local out
  out=$(
    . "$1"
    for t in "${TAGS[@]}"; do
      sr=false; requested_tag "$t" && sr=true
      jr=$(jq -nr --arg t "$t" "$HUMAN_ASK_JQ"'{tags: $t} | requested')
      [ "$sr" = "$jr" ] || echo "requested: shell $sr, jq $jr for tags='$t'"
    done
  )
  [ -z "$out" ] || { printf '%s\n' "$out"; return 1; }
}

@test "human_ask: the shell and jq item tests agree on every item" {
  run agree "$LIB"
  assert_success
  assert_output ''
}

@test "human_ask: negative control, a jq def that drifts from the shell test fails the agreement" {
  sed 's/test(" #?requested ")/test(" #requested ")/' "$LIB" > "$BATS_TEST_TMPDIR/lib.sh"
  run agree "$BATS_TEST_TMPDIR/lib.sh"
  assert_output --partial "requested: shell true, jq false for tags='requested'"
}

# jq_item <item json> <expr> -> the expr over one item, with the defs
jq_item() { . "$LIB"; jq -c "$HUMAN_ASK_JQ"" $2" <<<"$1"; }

@test "human_ask: an agent's #requested follow-up is no ask, the human's is" {
  run jq_item '{"tags":"x #requested","asker":"agent"}' 'human_ask'
  assert_output false
  run jq_item '{"tags":"x #requested","asker":"human"}' 'human_ask'
  assert_output true
  run jq_item '{"tags":"x requested"}' 'human_ask'
  assert_output true
  run jq_item '{"tags":"x"}' 'human_ask'
  assert_output false
}

@test "human_ask: urgent and plan items count only from the human, and a missing from is the human's" {
  run jq_item '{"priority":"urgent","from":"item:a"}' '[human_urgent_item, human_plan_item]'
  assert_output '[false,false]'
  run jq_item '{"priority":"urgent"}' 'human_urgent_item'
  assert_output true
  run jq_item '{"priority":"high","from":"human"}' 'human_urgent_item'
  assert_output false
  run jq_item '{"plan":"/p.md","from":"human"}' 'human_plan_item'
  assert_output true
  run jq_item '{"plan":"/p.md","from":"session"}' 'human_plan_item'
  assert_output false
  run jq_item '{"from":"human"}' 'human_plan_item'
  assert_output false
}

@test "human_ask: a fresh ask is a human_ask asked inside the window, never an agent's" {
  # asked 2026-11-28 ends 2026-11-29T00:00Z; the window reaches back 24h from now
  run jq_item '{"tags":"#requested","asked":"2026-11-28"}' 'fresh_ask(1795905600; 24)'   # 2026-11-28T22:40Z
  assert_output true
  run jq_item '{"tags":"#requested","asked":"2026-11-20"}' 'fresh_ask(1795905600; 24)'
  assert_output false
  run jq_item '{"tags":"#requested","asked":"2026-11-28","asker":"agent"}' 'fresh_ask(1795905600; 24)'
  assert_output false
  run jq_item '{"tags":"#requested"}' 'fresh_ask(1795905600; 24)'
  assert_output false
  run jq_item '{"tags":"#requested","asked":"2026-11-28"}' 'fresh_ask(1795905600; 0)'
  assert_output false
}
