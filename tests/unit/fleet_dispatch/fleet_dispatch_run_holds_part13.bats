#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split off fleet_dispatch_run_holds_part10.bats to keep each file under 220 s (ar-10489).
# shard-seconds: 104 (main run 50370465881's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

@test "pass record: a start on the human floor writes started 1, floor true and paced true (ar-5022, ar-9852)" {
  project game beta "$SANDBOX/repos/game"
  room_on_floor
  stub wt 'echo "game-agent-1"'
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":true,"paced":true}'
}

@test "pass record: a start with room under the pace writes floor false, the negative control of the floor start (ar-5022)" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":false,"paced":false}'
}

@test "pass record: a start that failed writes FAILED with the gate 'a start failed' (ar-5022)" {
  game_ready
  stub wt 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure
  assert_equal "$(last_pass)" '{"outcome":"FAILED","gate":"a start failed","started":0,"floor":false,"paced":false}'
}

# ar-9931: a kick stopped by TERM aborted 1 run in 30 with 134 ("longjmp causes uninitialized stack frame"). The TERM landed in
# round_watch's 1 s `read -t`, so its trap ran inside the read; once the trap outlasted the tick, bash jumped back
# into the read. Here the TERM lands 0.3 s into the watch and the trap outlasts the tick every time, which aborted the old
# watch 6 runs in 6 (bash 5.2 and 5.3). A TERM that came early would only pass the old watch, never fail the new one.
@test "round_watch: a TERM while it waits on the watch runs the trap to its exit, never a longjmp abort (ar-9931)" {
  stub inotifywait 'sleep 0.3; kill -TERM $PPID; exit 1'
  run bash -c 'source "$1/.local/src/fleet-dispatch/lib/queue.sh"; DIR=$2; w=
    trap '\''x=$(sleep 1.2); y=$(echo 1); echo trap-done; exit 143'\'' TERM
    round_watch "$2/wake.fifo"; echo "returned $?"' _ "$REPO_ROOT" "$SANDBOX"
  assert_failure 143
  assert_output 'trap-done'
}
