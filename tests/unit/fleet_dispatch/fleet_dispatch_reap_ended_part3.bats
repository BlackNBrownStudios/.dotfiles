#!/usr/bin/env bats
# A part of fleet_dispatch_reap_ended.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 156 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_reap_ended'


# ar-7078: ar-4985 parked in review on 2026-11-24 01:46 with .dotfiles#3343 open; it merged at 03:02 and the
# item sat a week, its note still reading "requeued".
@test "reap: a parked partial says so in its note, and goes back once the rest of its PRs merged after it parked" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes 'pr=o/game#12 o/game#13' open_pr=o/game#13 landed_by=s1=o/game#12 >/dev/null
  run cmd_reap
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r .state <<<"$it")" review
  run note_head "$it"
  assert_output 'session game-agent-1 ended again without its final landing; parked in review until its after: item or the rest of its PRs land'
  agent-queue set fix-crash review=2026-01-01T00:00:00Z >/dev/null
  # NEGATIVE CONTROLS: its PR still open, merged before it parked, or every PR already landed: it stays parked,
  # and the park note is written once.
  echo 'OPEN -' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  echo 'MERGED 2025-12-01T00:00:00Z' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  agent-queue set fix-crash 'landed_by=s1=o/game#12 s2=O/game#13' >/dev/null
  echo 'MERGED 2026-06-01T00:00:00Z' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r .state <<<"$it")" review
  [[ "$(jq -r .note <<<"$it")" != *"ended again"*"ended again"* ]] || fail 'the park note was written twice'
  agent-queue set fix-crash landed_by=s1=o/game#12 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 o/game#13 merged as a partial, now that o/game#13 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'queued yes'
  # That run also ends without the landing: it parks again, and the merge it acted on does not send it back.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
}


# Review of ar-6520: reap visits a waiting item each pass, so an ask closed without an answer (cancelled,
# superseded) or answered before the move releases it there, not only through requeue_waiting.
@test "reap: a partial waiting on an ask that closes with no delivered answer goes back for its final landing on the next pass" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  id=$(agent-ask post --project game --task fix-crash --options 'a=exempt it|b=keep the cap' 'exempt the gaps?')
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" waiting
  agent-ask cancel "$id" test >/dev/null 2>&1
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'queued yes'
}


# ar-2897: kblack0610/asset-library-hd#4, a repo gh does not know, logged "could not read PR" on every pass.
@test "reap: a gone item whose PR cannot be read is logged once, and goes to the agent board as a red once it has stood DISPATCH_ORPHAN_HOURS" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/pr.state"   # gh cannot read the PR
  run cmd_reap
  refute_output --partial 'agent row'
  run cmd_reap
  assert_equal "$(grep -c 'could not read PR o/game#12' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_equal "$(grep -c 'session game-agent-1 gone' "$NOTES_FIXTURE/calls.log")" 0
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  # it has stood DISPATCH_ORPHAN_HOURS: one #red agent row, no page, then nothing more
  sed -i "1s/^[0-9]*/$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (on the game board)'
  run cmd_reap
  refute_output --partial 'agent row'
  assert_equal "$(grep -c 'ptask game --agent add chore(review): reap has not read PR o/game#12.* (queue item fix-crash) #red #size/s --origin fleet-dispatch --why runtime-fault$' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 0
  # read again, it settles as usual
  printf 'OPEN - 1111111111111111111111111111111111111111 PENDING\n' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a PR read again left its stuck marker"
}


@test "reap: a merged PR whose forge reads no merge commit is logged once, and settles once the commit reads" {
  pr_item MERGED -
  run cmd_reap
  run cmd_reap
  assert_equal "$(grep -c 'merged with no merge commit its forge could read' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" done
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a settled item left its stuck marker"
}
