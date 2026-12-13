#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 94 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'fleet_dispatch_run_holds'


# ar-8065: each real room read leaves one room.jsonl line beside passes.jsonl, {ts, runnable, room, live, target, wake},
# which fleet-bench close_to_start_p90_s joins to the queue's closes and starts.
@test "room record: a pass writes the runnable items it saw, its room, live and the target; a held item is not runnable and a dry run writes none (ar-8065)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  six_of_six_units
  export ACCT_FLEET_CAP=10
  fleet_state 10
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  agent-queue add --project game --slug held-one --tags "at:2099-01-01T00:00" "held one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -s "$f" ] || fail "no room record"
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .live >= .target, .wake, (.ts | test("^20[0-9]{2}-"))]')" '[1,0,true,null,true]'
  local n; n=$(wc -l < "$f")
  # NEGATIVE CONTROL: a dry run reads the room but writes no record
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(wc -l < "$f")" "$n"
}


# ar-4935: room is the starts that fit a runnable item. A worker's free unit is no room for an item that stays here
# (cloud-ok, as stacked or red), so close_to_start_p90_s owes no start while this machine's units are full.
@test "room record: a worker's free unit is room only for an item it takes; an item that stays here on full units records room 0 (ar-4935)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  six_of_six_units
  # the pace has room for more, but this machine's memory holds no session (0 above the 20% floor)
  export ACCT_FLEET_CAP=10 FLEET_HOST=holder-a
  printf 'MemTotal: 10485760 kB\nMemAvailable: 2621440 kB\n' > "$DISPATCH_MEMINFO"
  WORKER_MEM=$(mem_slots 2) worker '2.0 16 1 50' true
  agent-queue add --project game --slug stays-here --priority high --tags cloud-ok "stays here" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -s "$f" ] || fail "no room record: $output"
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room]')" '[1,0]'
  # NEGATIVE CONTROL: the same item with no cloud-ok tag goes to the worker, so one of its free units is room
  agent-queue add --project game --slug goes-out --priority high "goes out" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room]')" '[2,1]'
}


@test "room record: each start uses up its place's units; two items that stay here take the one unit free here, not the worker's (ar-4935)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  six_of_six_units
  # this machine's memory holds 1 session and the worker 2: free units alone read room 3
  export ACCT_FLEET_CAP=10 FLEET_HOST=holder-a
  printf 'MemTotal: 10485760 kB\nMemAvailable: 3670016 kB\n' > "$DISPATCH_MEMINFO"
  WORKER_MEM=$(mem_slots 2) worker '2.0 16 1 50' true
  agent-queue add --project game --slug stays-a --priority high --tags cloud-ok "stays a" >/dev/null
  agent-queue add --project game --slug stays-b --priority high --tags cloud-ok "stays b" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -s "$f" ] || fail "no room record: $output"
  assert_equal "$(head -n 1 "$f" | jq -c '[.runnable, .room]')" '[2,1]'
}


@test "pass record: a start on the human floor writes started 1 and floor true (ar-5022)" {
  project game beta "$SANDBOX/repos/game"
  room_on_floor
  stub wt 'echo "game-agent-1"'
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":true}'
}


@test "pass record: a start with room under the pace writes floor false, the negative control of the floor start (ar-5022)" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":false}'
}


@test "pass record: a start that failed writes FAILED with the gate 'a start failed' (ar-5022)" {
  game_ready
  stub wt 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure
  assert_equal "$(last_pass)" '{"outcome":"FAILED","gate":"a start failed","started":0,"floor":false}'
}
