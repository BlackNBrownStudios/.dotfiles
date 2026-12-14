#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.
# shard-seconds: 309 (the sum of its tests' times in main run 48312435948, split off a file the table weighed higher; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

@test "fleet_first: a canary goes to a worker that does not list its class too, since workers fill first (ar-7338)" {
  project game beta "$SANDBOX/repos/game"   # no board row: the canary is the only item
  worker '2.0 16 1 50' true '[other-only]'
  agent-queue add --project game --slug c --from canary --tags canary "Canary eval c: run fleet-bench canary start c" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=c"
}

@test "fleet_first: a plain item goes to a worker that lists canary, since workers fill first (ar-7338)" {
  project game beta "$SANDBOX/repos/game"   # no board row: the queue item is the only one
  worker '2.0 16 1 50' true '[canary]'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

# 2026-12-03 to 12-05, razer-laptop holding the lease placed 211 of 580 starts on the workstation, its roomiest
# worker. The workstation goes last whatever host holds the lease (ar-7609); the test above is the negative control:
# a worker that is not the workstation still takes a plain item ahead of this machine.
@test "the workstation as a worker goes last: a plain item starts here while this machine has room (ar-7609)" {
  project game beta "$SANDBOX/repos/game"   # no board row: the queue item is the only one
  WORKER_LOCAL=1 worker '2.0 16 1 50'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  assert_not_called 'wt new --host'
}

@test "the workstation as a worker takes a plain item when this machine's pace holds it (ar-7609)" {
  project game beta "$SANDBOX/repos/game"
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  WORKER_LOCAL=1 worker '2.0 16 1 50'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

@test "an item this machine cannot run goes to the workstation ahead of here: no checkout here, or its cluster login, a red's too (ar-7609, ar-4554)" {
  project game beta "$SANDBOX/repos/game"
  WORKER_LOCAL=1 worker '2.0 16 1 50'
  export FLEET_LEASE_TOOLS_HOLDER=razer-laptop
  agent-queue add --project game --slug fix-cl --priority high --tags needs:cluster "Fix the cluster job" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-cl"
  # A red that needs the login goes there as well: a red stays here, but here it can never start (ar-7312 sat 10h, ar-4554).
  agent-queue add --project game --slug red-cl --priority high --tags 'red alert cause:ab12 needs:cluster' "check(alert): forge firing" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=red-cl"
  unset FLEET_LEASE_TOOLS_HOLDER
  rm -rf "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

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
