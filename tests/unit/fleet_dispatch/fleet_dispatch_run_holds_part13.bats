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

# ar-9931: a kick stopped by TERM aborted 1 run in 30 with 134 ("longjmp causes uninitialized stack frame"): its TERM landed in a
# `read -t` of the wait's own, so main's kick trap ran inside the read, and once the trap outlasted the tick bash jumped
# back into it. Here the TERM lands with the wait on its op and the trap outlasts a second.
@test "round_next: a TERM while it waits runs the trap to its exit, never a longjmp abort (ar-9931)" {
  run timeout 60 bash -c 'source "$1/.local/src/fleet-dispatch/lib/queue.sh"; DIR=$2 d=$2 served=
    dispatch_store() { kill -TERM "$3"; exec tail -f /dev/null --pid="$3"; }
    trap '\''x=$(sleep 1.2); y=$(echo 1); echo trap-done; exit 143'\'' TERM
    round_next 1; echo "returned $?"' _ "$REPO_ROOT" "$SANDBOX"
  assert_failure 143
  assert_output 'trap-done'
}

# ar-11333: a kick held the merge queue's "fast tier (unit 4/55)" to its deadline: `wait -n` missed a launch that ended
# as it was asked, and waited on the .wake watch alone. The miss is bash's own race (1 round in 189 to 4398 here), so no
# single run shows it; what holds is that nothing in fleet-dispatch waits by `wait -n`, and that round_wait reads each
# launch's rc, ended before it asks or after.
@test "round_wait: each launch's rc is read beside the wake watch, ended before the wait or after, and never by wait -n (ar-11333)" {
  run grep -rnE '^[^#]*\bwait +-[a-z]*n' "$REPO_ROOT/.local/src/fleet-dispatch" --include='*.sh' --include=fleet-dispatch
  assert_failure 1
  run timeout 60 bash -c 'source "$1/.local/src/fleet-dispatch/lib/queue.sh"; d=$2 DIR=$2 served= serve=1 rcs=()
    dispatch_store() { "$REPO/.local/bin/fleet-dispatch" store "$@"; }
    kick_serves() { :; }; say() { echo "said: $*"; }; declare -A left=(); REPO=$1
    mkfifo "$d/go"
    (exit 3) & left[$!]=0; wait $!
    (read -r _ <"$d/go"; exit 4) & left[$!]=1
    (exit 5) & left[$!]=2
    (echo >"$d/go") &
    round_wait; echo "rcs ${rcs[*]}, left ${#left[@]}, serve $serve"' _ "$REPO_ROOT" "$SANDBOX"
  assert_success
  assert_output 'rcs 3 4 5, left 0, serve 1'
}
