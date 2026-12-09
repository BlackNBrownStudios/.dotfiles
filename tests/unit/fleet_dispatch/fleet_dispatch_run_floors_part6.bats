#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 168 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


@test "memory room: with none here an item places on a worker or waits, and a red no worker may run waits too (ar-7433 P6)" {
  project game beta "$SANDBOX/repos/game"
  acct main:ok
  export DISPATCH_PER_PASS=3
  # Half a session above the 20% floor.
  printf 'MemTotal: 10485760 kB\nMemAvailable: 2621440 kB\n' > "$DISPATCH_MEMINFO"
  agent-queue add --project game --slug hi --priority high "plain high" >/dev/null
  # No worker takes it, so it waits rather than start here past the memory room.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'started queue item hi'
  assert_not_called 'wt new'
  # A worker with room takes it.
  worker '2.0 16 1 50' true
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item hi on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=hi"
  # A red stays on this machine (host_agent), and it waits for its memory as any start here does.
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'started queue item r1'
  # NEGATIVE CONTROL: with room for a session here, the red starts here, never on the worker.
  printf 'MemTotal: 10485760 kB\nMemAvailable: 3670016 kB\n' > "$DISPATCH_MEMINFO"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item r1'
  run grep -c 'host razer-laptop.*AGENT_QUEUE_ITEM=r1' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}
