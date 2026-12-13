#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 79 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'fleet_dispatch_run_holds'


@test "unpark of preempted sessions draws on the wake budget: 3 a settle window, the rest wait for a later pass" {
  mkdir -p "$PARKED_DIR"
  local i
  for i in 1 2 3 4 5; do
    printf '%s\n' "session=s$i" server=lab why=preempt "parked=$i" > "$PARKED_DIR/lab:s$i"
  done
  stub claude-acct 'echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"'
  preempt_items() { :; }
  live_units() { echo 0; }
  item_sessions() { :; }
  TARGET=10 DRY=0
  run unpark_preempted
  assert_success
  assert_equal "$(grep -c 'claude-acct unpark' "$NOTES_FIXTURE/calls.log")" 3
  assert_called 'claude-acct unpark lab:s3'
  assert_not_called 'claude-acct unpark lab:s4'
  assert_output --partial 'unpark lab:s4 waits for the wake budget'
}

@test "project share: at or over its cap a capped project's item waits and another project's starts; an empty table is off" {
  export ACCT_FLEET_CAP=1
  two_items
  share_history 1 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: game 1 of 2 items started in 24h, 50% against a 30% cap: full'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  assert_output --partial 'passed 1 item held by project share: game started 1 of the 2 items in 24h, at or over its 30% (DISPATCH_PROJECT_SHARE)'
  [ -n "$(qitem queued fix-game)" ] || fail "the held capped item stays queued"
  # The negative control: the same queue with the cap off starts the head of it.
  agent-queue move fix-game done --status cancelled >/dev/null; agent-queue move fix-app done --status cancelled >/dev/null
  agent-queue add --project game --slug fix-game-2 --priority high "fix the game" >/dev/null
  agent-queue add --project app --slug fix-app-2 --priority low "fix the app" >/dev/null
  DISPATCH_PROJECT_SHARE='' run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-game-2'
  refute_output --partial 'project share'
}

@test "project share: under the cap, or for an urgent or #requested item, a capped project's item starts" {
  two_items
  share_history 1 3
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started game-agent-1: game: fix-game'
  refute_output --partial 'project share'
  share_history 2 0   # 3 of 6 now
  for t in "--priority urgent" "--tags requested"; do
    agent-queue list --json --state active 2>/dev/null | jq -r 'select(.project == "game") | .slug' | while read -r s; do agent-queue move "$s" done --status cancelled >/dev/null; done
    # shellcheck disable=SC2086 # $t is two words on purpose
    agent-queue add --project game --slug "ask-$RANDOM" $t "the human's ask" >/dev/null
    : > "$NOTES_FIXTURE/calls.log"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_success
    assert_output --partial 'started game-agent-1: game: ask-'
    refute_output --partial 'held by project share'
  done
}
