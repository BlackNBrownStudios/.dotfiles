#!/usr/bin/env bats
# fleet-dispatch reap of a partial item parked in review: its one open final PR gets an owner (settle_partial,
# partial_final, ar-6980). The other partial cases are in fleet_dispatch_reap_ended.bats.
# The setup and fixtures are in common.bash beside it.
# shard-seconds: 40 (estimated: five reap tests; tests/shard.sh reads it until main's table lists this file)

load 'common'

# partial_park <state of o/game#13> -- pr_item's fix-crash merged o/game#12 as a partial, its final PR o/game#13
# opened, and two runs ended without the final landing, so it parked in review with its stuck row. gh answers
# PR 13 from pr.13 and any other from pr.state.
partial_park() {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes landed_by=s1=o/game#12 >/dev/null
  run cmd_reap
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 open_pr=o/game#13 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; case " $* " in *" 13 "*) cat "$NOTES_FIXTURE/pr.13" ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
  printf '%s\n' "$1" > "$NOTES_FIXTURE/pr.13"
}

# ar-6980: a final PR still pending gets no owner yet. Its merge re-arms the item by partial_rest_merged
# (ar-7078), tested in fleet_dispatch_reap_ended.bats.
@test "reap: a parked partial whose final PR is open with checks pending stays parked and unowned" {
  local h1=1111111111111111111111111111111111111111
  partial_park "OPEN - $h1 PENDING"
  run cmd_reap
  refute_output --partial 'fix-crash'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .pr_owner // ""] | join("|")' <<<"$it")" 'review|'
}

# ar-6980: db-423 and db-519 parked behind open final PRs, and nothing gave those PRs an owner.
@test "reap: a parked partial whose final PR reads green gets a lander on that PR, and parks again, unrequeued, when the lander ends" {
  local h1=1111111111111111111111111111111111111111
  partial_park "OPEN - $h1 PASS"
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#13 green at ${h1:0:12}, try 1 of 2)"
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .pr_owner, .partial, .open_pr] | join("|")' <<<"$it")" 'queued|land|yes|o/game#13'
  run land_brief "$it" claude
  assert_output --partial 'Its PR o/game#13 is open and green'
  assert_output --partial 'agent-land 13 --repo o/game --item fix-crash'
  refute_output --partial 'o/game#12'
  # The lander ends without merging: it parks for the next owner try, with no partial-brief requeue between.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#13 green at ${h1:0:12}, try 2 of 2)"
}

@test "reap: a parked partial whose final PR reads red gets fix-ci on that PR" {
  local h1=1111111111111111111111111111111111111111
  partial_park "OPEN - $h1 FAIL"
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#13 red at ${h1:0:12}, try 1 of 2)"
  run fix_ci_brief "$(agent-queue show fix-crash --json)" claude
  assert_output --partial '/fix-ci o/game#13'
  assert_output --partial 'gh pr checkout 13 -R o/game'
}

# Review of ar-6980: pr_owner: from the item's own start (an adopted lander, a legal-pr or trainee item) is not
# this path's owner, so a partial it merged still gets its one requeue for the final landing.
@test "reap: a lander item that merged a partial still gets its requeue for the final landing" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes landed_by=s1=o/game#12 pr_owner=land open_pr=o/game#12 >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
}

@test "reap: a parked partial with one final PR closed gets no owner for its other open one" {
  local h1=1111111111111111111111111111111111111111
  partial_park "OPEN - $h1 PASS"
  agent-queue set fix-crash 'open_pr=o/game#14 o/game#13' >/dev/null
  gh_script 'case " $* " in *" 13 "*) cat "$NOTES_FIXTURE/pr.13" ;; *" 14 "*) echo "CLOSED - - -" ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .open_pr] | join("|")' <<<"$it")" 'review|o/game#14 o/game#13'
}
