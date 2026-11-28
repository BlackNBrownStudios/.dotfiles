#!/usr/bin/env bats
# lib/human-ask.sh: the one home of "did the human ask for this", read by agent-queue and fleet-dispatch.
# The item tests are written twice, in jq (dispatch) and in shell (agent-queue's cancel guard), so the first
# test holds the two to one truth table; the rest pin each predicate and the caller tests.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LIB="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)/.local/lib/human-ask.sh"
}

FROMS=(human item:x session ask:1)
TAGS=("" "requested" "#requested" "a requested b" "unrequested" "#requestedx" "red")

# agree <lib> -> each (from, tags) answered the same by shell human_work and jq human_work, and by
# requested_tag and the jq `requested` def; prints each difference.
agree() {
  local out
  out=$(
    . "$1"
    for f in "${FROMS[@]}"; do for t in "${TAGS[@]}"; do
      sh=false; human_work "$f" "$t" && sh=true
      sr=false; requested_tag "$t" && sr=true
      jw=$(jq -nr --arg f "$f" --arg t "$t" "$HUMAN_ASK_JQ"'{from: $f, tags: $t} | human_work')
      jr=$(jq -nr --arg t "$t" "$HUMAN_ASK_JQ"'{tags: $t} | requested')
      [ "$sh" = "$jw" ] || echo "human_work: shell $sh, jq $jw for from=$f tags='$t'"
      [ "$sr" = "$jr" ] || echo "requested: shell $sr, jq $jr for tags='$t'"
    done; done
  )
  [ -z "$out" ] || { printf '%s\n' "$out"; return 1; }
}

@test "human_ask: the shell and jq item tests agree on every item" {
  run agree "$LIB"
  assert_success
  assert_output ''
}

@test "human_ask: negative control, a jq def that drifts from the shell test fails the agreement" {
  sed 's/^def human_work: human_from or requested;/def human_work: human_from;/' "$LIB" > "$BATS_TEST_TMPDIR/lib.sh"
  run agree "$BATS_TEST_TMPDIR/lib.sh"
  assert_output --partial 'human_work: shell true, jq false for from=item:x tags='"'requested'"
}

# jq <item json> <expr> -> the expr over one item, with the defs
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

# caller <env...> -- <fn> <args> -> the function's exit code with a queue whose item AGENT_QUEUE_ITEM names
# has origin $ORIGIN (find_item and fm_get are agent-queue's, stubbed).
caller() {
  local envs=() ; while [ "$1" != -- ]; do envs+=("$1"); shift; done; shift
  env -u CLAUDE_CODE_ENTRYPOINT -u AGENT_QUEUE_ITEM "${envs[@]}" bash -c '
    . "$0"
    find_item() { [ "$1" = known ] && echo /q/known.md; }
    fm_get() { echo "$ORIGIN"; }
    "$@" && echo yes || echo no' "$LIB" "$@"
}

@test "human_ask: hand_caller is the human at a terminal or in a session they opened, never a headless run or an agent's item" {
  run caller -- hand_caller "" ""
  assert_output yes
  run caller -- hand_caller human human
  assert_output yes
  run caller -- hand_caller item:x item:x
  assert_output no
  run caller CLAUDE_CODE_ENTRYPOINT=sdk-cli -- hand_caller "" ""
  assert_output no
  run caller AGENT_QUEUE_ITEM=known ORIGIN=hand -- hand_caller "" ""
  assert_output yes
  run caller AGENT_QUEUE_ITEM=known ORIGIN=resume -- hand_caller "" ""
  assert_output yes
  run caller AGENT_QUEUE_ITEM=known ORIGIN=dispatch -- hand_caller "" ""
  assert_output no
  run caller AGENT_QUEUE_ITEM=gone ORIGIN=hand -- hand_caller "" ""
  assert_output no
}

@test "human_ask: human_at_hand is from human with no queue item and no headless run" {
  run caller -- human_at_hand human
  assert_output yes
  run caller -- human_at_hand item:x
  assert_output no
  run caller -- human_at_hand ""
  assert_output no
  run caller AGENT_QUEUE_ITEM=known ORIGIN=hand -- human_at_hand human
  assert_output no
  run caller CLAUDE_CODE_ENTRYPOINT=sdk-cli -- human_at_hand human
  assert_output no
}

@test "human_ask: human_session is an interactive session only" {
  run caller CLAUDE_CODE_ENTRYPOINT=cli -- human_session
  assert_output yes
  run caller CLAUDE_CODE_ENTRYPOINT=sdk-cli -- human_session
  assert_output no
}
