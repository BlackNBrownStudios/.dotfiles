#!/usr/bin/env bats
# A part of fleet_dispatch_reap_pr.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 104 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'fleet_dispatch_reap_pr'


# 2026-11-29: 21 of the last 40 playground heads given a fix-ci try were red only on the merge gate's
# "re-gate: main changed" line (#3227 spent 7), which the train's next gate clears and no fix can (ar-6427).
@test "reap: a PR red only on the merge gate's re-gate waits on the gate with no fix try, read once a head; past the wait, fix-ci" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  regate_gh
  ann 51 're-gate: main changed Assets/A.cs that EditMode depends on since run 9 tested abc123'
  fix_ended "$h1" FAIL MERGEABLE 7 51
  run cmd_reap
  assert_success
  refute_output --partial 'fix-ci queue item'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // "", .pr_owner // "", (.regate_wait | split(" ") | [.[0], .[2]] | join(" "))] | join("|")')" "review|||$h1 51"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .note)" "PR o/game#12 waits on the merge gate's re-gate at ${h1:0:12}: red only on main moving under its green gate; fix-ci takes it after 12h"
  # the next pass reads the stamp, not the annotations, and says nothing again
  run cmd_reap
  assert_equal "$(grep -c 'check-runs/51/annotations' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // ""] | join("|")')" 'review|'
  # the gate ran again and main had moved again: a new job, the same wait
  local t; t=$(agent-queue show fix-crash --json | jq -r '.regate_wait | split(" ")[1]')
  ann 61 're-gate: main changed Assets/B.cs that EditMode depends on since run 10 tested abc124'
  fix_ended "$h1" FAIL MERGEABLE 8 61
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .regate_wait] | join("|")')" "review|$h1 $t 61"
  # NEGATIVE CONTROL: a wait past DISPATCH_REGATE_HOURS (a member the train dropped) is fix-ci's
  agent-queue set fix-crash "regate_wait=$h1 $(($(date +%s) - 13 * 3600)) 61" >/dev/null
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
}


@test "reap: a re-gate red beside a real failure, or a real red alone, still spends a fix-ci try" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  regate_gh
  # NEGATIVE CONTROL: the gate line is a re-gate, and a test job is red too
  ann 51 're-gate: main changed Assets/A.cs that EditMode depends on since run 9 tested abc123' 'a Checks job ended failure'
  ann 52 'Expected 3 but was 4'
  fix_ended "$h1" FAIL MERGEABLE 7 51,52
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .regate_wait)" "$h1 - 51,52"
  # NEGATIVE CONTROL: a real test red, no gate line at all
  ann 53 'Expected 3 but was 4'
  fix_ended "$h2" FAIL MERGEABLE 8 53
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h2:0:12}"
}


# ucp-486 and ucp-486-finish-landing both named #2127 (set pr= is never refused) and each got an owner.
@test "reap: two items parked on one PR get one owner, the one queued first; the other stays in review, said once" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item twin lab:game-agent-1 '' '' human review
  agent-queue set twin pr=o/game#12 >/dev/null
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'fix-ci queue item twin'
  assert_equal "$(agent-queue show twin --json | jq -r '[.state, .fix_tries // "", .note] | join("|")')" 'review||PR o/game#12 is worked by queue item fix-crash'
  run cmd_reap
  refute_output --partial 'fix-ci queue item twin'
  assert_equal "$(grep -c 'queue item twin: PR o/game#12 red .*, left to queue item fix-crash' "$FLEET_DISPATCH_JOURNAL")" 1
  # NEGATIVE CONTROL: on a PR of its own, the twin gets its owner
  agent-queue set twin pr=o/game#13 >/dev/null
  run cmd_reap
  assert_output --partial 'fix-ci queue item twin (PR o/game#13'
}


@test "reap: a spent PR whose agent board refuses the row keeps its old stamp, so the next pass files it" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  touch "$NOTES_FIXTURE/refuse.game"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, not filed: the game board did not take the row (notes exit 1))'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.fix_human // ""')" ""
  rm "$NOTES_FIXTURE/refuse.game"
  fix_ended "$h1" FAIL; run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (PR o/game#12 red after 2 fix-ci tries, on the game board)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .fix_human)" "$h1 fix"
  fix_ended "$h1" FAIL; run cmd_reap
  refute_output --partial 'fix-crash'
}
