#!/usr/bin/env bats
# reap on a parked partial item whose last PR is still open (settle_partial's own_parked_pr branch).
# ar-6986: ar-5454 landed nine repos as partials, its last PR (tilecast#24) went red, and the parked item
# got no owner for 10h, so pr-blocked tripped. The other partial cases are in fleet_dispatch_reap_ended.bats.
# The setup and fixtures are in common.bash beside it.

load 'common'

H1=1111111111111111111111111111111111111111
H2=2222222222222222222222222222222222222222

# parked_partial <ci> -- fix-crash merged one PR as a partial, its requeued run ended without the final
# landing, and its last PR o/game#12 is open at H1 with checks <ci>: the second reap parks it.
parked_partial() {
  pr_item OPEN
  agent-queue set fix-crash partial=yes >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash'
  printf 'OPEN - %s %s\n' "$H1" "$1" > "$NOTES_FIXTURE/pr.state"
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
}

@test "reap: a parked partial whose last PR is open gets own_parked_pr's owner, not a stuck row" {
  # NEGATIVE CONTROL: with no OPEN branch the second end filed the chore(land) row and nobody owned the red PR.
  parked_partial PENDING
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.state + "|" + (.partial_parked != null | tostring)')" "review|true"
  assert_not_called 'notes --profile bnb ptask game --owner agent add chore(land)'
  printf 'OPEN - %s FAIL\n' "$H1" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${H1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries, .partial] | join("|")')" "queued|1 $H1|yes"
  assert_not_called 'notes --profile bnb ptask game --owner agent add chore(land)'
}

@test "reap: a parked partial's fix-ci run that ends red gets its next fix-ci try, not another final landing" {
  # NEGATIVE CONTROL: own_parked_pr's note dropped the "ended: its final landing" marker, so with no
  # partial_parked stamp this pass requeued a third final-landing run instead of try 2.
  parked_partial FAIL
  run cmd_reap
  assert_output --partial 'try 1 of 2'
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  agent-queue move fix-crash review >/dev/null
  printf 'OPEN - %s FAIL\n' "$H2" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${H2:0:12}, try 2 of 2)"
  refute_output --partial 'requeued queue item fix-crash'
}

@test "reap: a parked partial whose last PR is pending waits in review for its checks" {
  parked_partial PENDING
  run cmd_reap
  printf 'OPEN - %s PENDING\n' "$H1" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  assert_not_called 'notes --profile bnb ptask game --owner agent add chore(land)'
}

@test "reap: a parked partial whose last PR is green gets a lander" {
  parked_partial PASS
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${H1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner, .partial_parked] | join("|")')" "queued|land|o/game#12"
}

# Review of ar-6986: own_parked_pr's pr_owner and tries outrank the partial brief in item_brief, so a final-landing
# requeue that kept them briefed the run to fix a PR that had merged.
@test "reap: a parked partial whose PR merged after a fix-ci try goes back for its final landing without that try's owner" {
  parked_partial FAIL
  run cmd_reap
  assert_output --partial 'try 1 of 2'
  # Its lander runs and ends: a queued item no session worked is refused review (ar-11963).
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-2 >/dev/null
  agent-queue move fix-crash review >/dev/null
  agent-queue set fix-crash review=2026-01-01T00:00:00Z >/dev/null
  echo 'MERGED 2026-06-01T00:00:00Z' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_output --partial 'ended: its final landing, after a PR merged as a partial, now that o/game#12 merged)'
  # NEGATIVE CONTROL: without the unpark drop (pr_owner_drop) this read "queued|fix|1 <head>|o/game#12".
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, (.pr_owner // ""), (.fix_tries // ""), (.partial_parked // "")] | join("|")')" "queued|||"
}

# handed_off_partial -- ar-7559: fix-crash merged one PR as a partial, and agent-land's wait_handoff handed it off to
# review awaiting its last PR o/game#12 (end_reason handoff, awaiting:); its head is on the trunk.
handed_off_partial() {
  pr_item OPEN
  agent-queue set fix-crash partial=yes >/dev/null
  mkdir -p "$HOME/.claude/plans"
  echo 'agent-land 12 --item fix-crash' > "$HOME/.claude/plans/fix-crash-land.md"
  agent-queue handoff fix-crash --note "$HOME/.claude/plans/fix-crash-land.md" --dir "$SANDBOX/repos/game" --await o/game#12 >/dev/null
}

@test "reap: a partial handed off awaiting its open PR waits on the checks, then gets a lander" {
  # NEGATIVE CONTROL: without awaits_checks this first pass requeued it for its final landing while the checks ran.
  handed_off_partial
  printf 'OPEN - %s PENDING\n' "$H1" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial_parked] | join("|")')" "review|o/game#12"
  assert_not_called 'notes --profile bnb ptask game --owner agent add chore(land)'
  printf 'OPEN - %s PASS\n' "$H1" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${H1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner, .partial] | join("|")')" "queued|land|yes"
}

@test "reap: a partial handed off awaiting a PR no longer open goes back for its final landing, not a stuck row" {
  # NEGATIVE CONTROL (review of ar-7559): parked on the awaited PR whatever its state, this filed chore(land) at once.
  handed_off_partial
  printf 'CLOSED - %s FAIL\n' "$H1" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, (.partial_parked // "")] | join("|")')" "queued|"
  assert_not_called 'notes --profile bnb ptask game --owner agent add chore(land)'
}

# open_pr_partial -- ar-8929: fix-crash merged o/game#12 and #13 as partials (pr:), and its last landing's PR
# o/game#14 sits in open_pr: alone, as p27's unity-core-playground#3422 did. The gh stub answers each PR from
# $NOTES_FIXTURE/pr.<number>. Its first run is requeued for the final landing; the requeued run ends too.
set_pr() { printf '%s\n' "$2" > "$NOTES_FIXTURE/pr.$1"; }
open_pr_partial() {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes 'pr=o/game#12 o/game#13' open_pr=o/game#14 >/dev/null
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; [ -s "$NOTES_FIXTURE/pr.$3" ] || exit 1; cat "$NOTES_FIXTURE/pr.$3"'
  set_pr 12 'MERGED 2026-01-02T00:00:00Z'
  set_pr 13 'MERGED 2026-01-02T00:00:00Z'
  set_pr 14 "OPEN - $H1 PENDING"
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash'
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
}

@test "reap: a parked partial whose only open PR is in open_pr: gets own_parked_pr's owner, and unparks once it merges" {
  # NEGATIVE CONTROL: reading only pr:, every ref was MERGED, so the open PR got no lander and the item parked for good.
  open_pr_partial
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial_parked] | join("|")')" "review|o/game#12 o/game#13 o/game#14"
  assert_not_called 'notes --profile bnb ptask game --owner agent add chore(land)'
  set_pr 14 "OPEN - $H1 PASS"
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#14 green at ${H1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner] | join("|")')" "queued|land"
  # Its lander is briefed on the open PR, not on the merged refs in pr:.
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial 'Its PR o/game#14 is open and green'
  assert_output --partial 'gh pr checkout 14 -R o/game'
  # Its lander ends with the PR merged after the item parked: the next pass goes back for the final landing, once.
  # Its lander runs and ends: a queued item no session worked is refused review (ar-11963).
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-2 >/dev/null
  agent-queue move fix-crash review >/dev/null
  agent-queue set fix-crash review=2026-01-01T00:00:00Z >/dev/null
  set_pr 14 'MERGED 2026-06-01T00:00:00Z'
  run cmd_reap
  assert_output --partial 'ended: its final landing, after a PR merged as a partial, now that o/game#12 o/game#13 o/game#14 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, (.pr_owner // ""), (.partial_parked // ""), (.own_pr // "")] | join("|")')" "queued|||"
}

@test "reap: a parked partial whose rest PR has no change left closes on its merged PR" {
  # NEGATIVE CONTROL: partial_waits_on counted o/game#13 after it closed with nothing left to land (no changed file,
  # additions and deletions 0), so the item sat parked in review after o/game#12 merged, as p18r did on
  # kblack0610/.dotfiles-private#338 after .dotfiles#5230 (12-16 to 12-17, ar-10147). The stub prints pr.13 as
  # rest_void reads it: state, changedFiles, additions, deletions.
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes 'pr=o/game#12 o/game#13' open_pr=o/game#13 landed_by=s1=o/game#12 >/dev/null
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; [ -s "$NOTES_FIXTURE/pr.$3" ] || exit 1; cat "$NOTES_FIXTURE/pr.$3"'
  # While o/game#13 still carries a change, its runs end without the final landing and it parks in review.
  set_pr 12 "MERGED $OID"
  set_pr 13 'CLOSED 2 3 1'
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash'
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join("|")')" "review|yes"
  # A file with no line change (a binary asset) is still a change: it stays parked.
  set_pr 13 'CLOSED 1 0 0'
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join("|")')" "review|yes"
  # An open one reads 0/0 before gh has computed its diff: it stays parked.
  set_pr 13 'OPEN 0 0 0'
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join("|")')" "review|yes"
  # Its branch caught up with a base that landed the same change and it closed: nothing is left, so it settles on o/game#12.
  set_pr 13 'CLOSED 0 0 0'
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr, .open_pr, (.partial // "")] | join("|")')" "done|o/game#12||"
  grep -qF -- '- [x] fix crash' "$NOTES_FIXTURE/rows.game.agent"
}
