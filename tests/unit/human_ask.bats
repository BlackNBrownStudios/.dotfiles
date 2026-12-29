#!/usr/bin/env bats
# lib/human-ask.sh: the one home of "did the human ask for this" in jq, read by fleet-dispatch.
# Rust holds the twins (fleet src/queue/tags.rs requested, src/queue/hold.rs human_work), so the first test
# holds the jq `requested` def to their truth table; the rest pin each predicate. The caller questions are
# lib/caller.sh's (tests/unit/caller_lib.bats).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LIB="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)/.local/lib/human-ask.sh"
}

# tags -> what tags::requested answers for them: a whole word requested or #requested
TABLE=("|false" "requested|true" "#requested|true" "a requested b|true" "unrequested|false" "#requestedx|false" "red|false")

# agree <lib> -> each tags answered by the jq `requested` def as TABLE says; prints each difference.
agree() {
  local out
  out=$(
    . "$1"
    for row in "${TABLE[@]}"; do
      t=${row%|*} want=${row##*|}
      jr=$(jq -nr --arg t "$t" "$HUMAN_ASK_JQ"'{tags: $t} | requested')
      [ "$want" = "$jr" ] || echo "requested: want $want, jq $jr for tags='$t'"
    done
  )
  [ -z "$out" ] || { printf '%s\n' "$out"; return 1; }
}

@test "human_ask: the jq requested def answers the Rust truth table on every item" {
  run agree "$LIB"
  assert_success
  assert_output ''
}

@test "human_ask: negative control, a jq def that drifts from the truth table fails it" {
  sed 's/test(" #?requested ")/test(" #requested ")/' "$LIB" > "$BATS_TEST_TMPDIR/lib.sh"
  run agree "$BATS_TEST_TMPDIR/lib.sh"
  assert_output --partial "requested: want true, jq false for tags='requested'"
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
