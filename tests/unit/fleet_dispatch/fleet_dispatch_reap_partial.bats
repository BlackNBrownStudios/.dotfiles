#!/usr/bin/env bats
# fleet-dispatch reap of a partial item parked in review: read again by its final PR (settle_partial,
# partial_final, ar-6980). The other partial cases are in fleet_dispatch_reap_restore_part2.bats.
# The setup and fixtures are in common.bash beside it.
# shard-seconds: 30 (estimated: three reap tests; tests/shard.sh reads it until main's table lists this file)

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

# ar-6980: can-we-update-our-gleaming-axolo-p1 sat in review six days after its final PR .dotfiles#3343
# merged, since a parked partial was never read again.
@test "reap: a parked partial whose final PR merged another way closes done ok with both merges recorded" {
  local h1=1111111111111111111111111111111111111111
  partial_park "OPEN - $h1 PENDING"
  # NEGATIVE CONTROL: its final PR open with checks pending, it stays parked, unowned for now.
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.13"
  run cmd_reap
  assert_success
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .status, .partial // "", .pr, .merged] | join("|")' <<<"$it")" "done|ok||o/game#12 o/game#13|$OID $OID"
  grep -qF 'queue item fix-crash done: its final landing o/game#12 o/game#13 merged after it parked' "$FLEET_DISPATCH_DIR/log.md" || fail 'close not logged'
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
