#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split off fleet_dispatch_run_holds_part2.bats to keep each file under 220 s (ar-10489).
# shard-seconds: 114 (main run 50370465881's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

@test "negative control: under a fleet-assess HOLD here with a worker open, a heavy item no worker takes starts nowhere" {
  project game beta "$SANDBOX/repos/game"   # no board row: the heavy item is the only work
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  # Room for one light session, so the heavy item (2) does not fit there.
  WORKER_MEM='mem 67108864 14994637 - - - 0' worker '2.0 16 1 50'
  agent-queue add --project game --slug bake-lights --priority high "Bake the lights" >/dev/null
  sed -i '/^mode:/a weight: heavy' "$AGENT_QUEUE_DIR"/queued/*-bake-lights.md
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fleet-assess says HOLD, and no fleet worker takes it'
  assert_not_called 'wt new'
}

# 2026-11-18: razer-laptop's load per core read 0.27 while 52 freqtrade pods held 10.7 GB of its 32,
# so load alone would have placed sessions on it until it ran out of memory.
@test "a worker under the memory floor, or one that reports no memory, takes nothing; one over it takes the item" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  WORKER_MEM='mem 67108864 8053063 - - - 0' worker '2.0 16 1 12'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop has room for 0 more sessions ('
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new --host'
  WORKER_MEM='' worker '2.0 16 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop did not report its memory (fleet-dispatch mem there'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new --host'
  # The floor is the knob: the same worker, 1.5 GiB over a 12% floor, takes the item at that floor.
  WORKER_MEM='mem 67108864 9625927 - - - 0' worker '2.0 16 1 14'
  DISPATCH_HOST_MEM_MIN_PCT=12 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

# 2026-11-25: tuf-b550 read 101-105 C at under 1x cores and powered off at 110 C, so heat holds a worker at any load.
@test "a worker whose CPU reads at or over the critical mark takes nothing, and the skip names its temperature" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  worker '2.0 16 1 50 0 1 101.5'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop: CPU at 101.5 C is at or over the 100 C critical mark'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new --host'
  # At the mark exactly it still holds; the mark is cpu-temp.sh's knob.
  worker '2.0 16 1 50 0 1 100.0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop: CPU at 100.0 C is at or over the 100 C critical mark'
  # Negative control: under the mark, no sensor (-) and an older probe with no field all take the item.
  for p in '2.0 16 1 50 0 1 99.9' '2.0 16 1 50 0 1 -' '2.0 16 1 50 0 1'; do
    worker "$p"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
    refute_output --partial 'critical mark'
  done
  worker '2.0 16 1 50 0 1 96'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

# 2026-11-18: canary work filled the workstation first while razer-laptop sat idle.
@test "fleet_first: a canary item goes to a worker that lists canary while this machine has room" {
  project game beta "$SANDBOX/repos/game"   # no board row: the canary is the only item
  worker '2.0 16 1 50' true '[canary]'
  agent-queue add --project game --slug c --from canary --tags canary "Canary eval c: run fleet-bench canary start c" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=c"
}

@test "fleet_first: a canary starts here when the worker that lists canary does not take a session" {
  project game beta "$SANDBOX/repos/game"   # no board row: the canary is the only item
  WORKER_MEM='mem 67108864 8053063 - - - 0' worker '2.0 16 1 12' true '[canary]'   # under its memory floor
  agent-queue add --project game --slug c --from canary --tags canary "Canary eval c: run fleet-bench canary start c" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item c'
  assert_not_called 'wt new --host'
}
