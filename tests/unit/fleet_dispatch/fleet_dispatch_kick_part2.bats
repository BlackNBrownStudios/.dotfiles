#!/usr/bin/env bats
# A part of fleet_dispatch_kick.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).

load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'


@test "fleet-dispatch-kick.path watches the wake file, starts the kick runner, and is enabled by default.target.wants" {
  local u="$REPO_ROOT/.config/systemd/user"
  grep -qxF 'PathChanged=%h/.agent/dispatch/.wake' "$u/fleet-dispatch-kick.path"
  grep -qxF 'Unit=agentctl@fleet-dispatch-kick.service' "$u/fleet-dispatch-kick.path"
  [ "$(readlink "$u/default.target.wants/fleet-dispatch-kick.path")" = ../fleet-dispatch-kick.path ] || fail "the .path is not wanted by default.target"
  # The writer and the watcher agree on the file: a wake on a bare HOME lands where the .path looks.
  local h="$BATS_TEST_TMPDIR/wake-home"
  (unset AGENT_STORE_DIR FLEET_DISPATCH_DIR; HOME="$h"; . "$REPO_ROOT/.local/lib/dispatch-wake.sh"; dispatch_wake test)
  [ -f "$h/.agent/dispatch/.wake" ] || fail "dispatch_wake did not write the %h/.agent/dispatch/.wake the .path watches"
}


# systemd drops a wake that lands while the kick runs, so a kick reads the queue again when .wake moved.
# agent-hold is read once a round: the stub writes the wake on the first read only (the write that lands mid-run).
@test "a kick whose wake file moved during its run reads the queue again, once for each move" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the add is a wake of its own
  stub agent-hold "case \"\$*\" in 'check dispatch'*) echo \"\$*\" >> '$SANDBOX/hold.calls'; [ -e '$SANDBOX/hold.done' ] || { : > '$SANDBOX/hold.done'; echo mid-run > '$FLEET_DISPATCH_DIR/.wake'; };; esac; exit 0"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  # Round one starts the item (its start reads the hold again), round two finds the queue empty. The wake landed
  # before round one's queue read, which holds it, so no serve reads it again beside the launch (ar-8458).
  assert_output --partial 'kick: started queue item'
  refute_output --partial 'reading it beside them'
  assert_output --partial 'kick: nothing queued to start'
  assert_equal "$(grep -c 'check dispatch' "$SANDBOX/hold.calls")" 3
  [ -n "$(qitem running mine)" ] || fail "the item did not start"
}


@test "a kick whose wake file did not move reads the queue once, so its own starts never loop it" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the add is a wake of its own
  stub agent-hold "echo \"\$*\" >> '$SANDBOX/hold.calls'; exit 0"   # two reads: the gate, then the start's own
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: started queue item'
  refute_output --partial 'nothing queued'
  assert_equal "$(wc -l < "$SANDBOX/hold.calls")" 2
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "the kick's own start wrote a wake"
}


@test "a kick launches a round's starts at once, and its whole room starts (ar-4935)" {
  five_items
  # Launches 1 to 3 each say so on in.<k> and hold in wt new until go.<k>: in.3 arrives only while all three
  # are in wt new at once, which a launch loop that waits on each start never reaches.
  local k pid
  for k in 1 2 3; do mkfifo "$SANDBOX/in.$k" "$SANDBOX/go.$k"; done
  wt_counted "if [ -p '$SANDBOX/in.'\$k ]; then echo in > '$SANDBOX/in.'\$k; cat '$SANDBOX/go.'\$k >/dev/null; fi; echo \"game-agent-\$k\""
  release() { for k in 1 2 3; do timeout 10 bash -c ': > "$1"' _ "$SANDBOX/go.$k" || true; done; }
  "$REPO_ROOT/.local/bin/fleet-dispatch" kick > "$SANDBOX/kick.out" 2>&1 &
  pid=$!
  for k in 1 2 3; do
    timeout 30 cat "$SANDBOX/in.$k" >/dev/null || { release; wait "$pid"; fail "launch $k never ran beside the others: $(cat "$SANDBOX/kick.out")"; }
  done
  release
  wait "$pid" || fail "the kick failed: $(cat "$SANDBOX/kick.out")"
  run cat "$SANDBOX/kick.out"
  assert_equal "$(grep -c 'started queue item' <<<"$output")" 5
  assert_output --regexp 'kick steps: pr waits [0-9]+s, gates '
  refute_output --partial 'under-used'
  refute_output --partial 'could not start'
  assert_equal "$(running_n)" 5
  assert_equal "$(queued_n)" 0
}


@test "a launch that fails leaves the round's other starts started and gives its units to the next pick (ar-4935)" {
  five_items
  export ACCT_FLEET_CAP=3
  wt_counted 'if [ "$k" = 2 ]; then echo "command too long" >&2; exit 1; fi; echo "game-agent-$k"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'command too long'
  assert_equal "$(grep -c 'kick: could not start queue item' <<<"$output")" 1
  # Three units: the round's two starts and the one the next round picks with the failed launch's unit.
  assert_equal "$(grep -c 'started queue item' <<<"$output")" 3
  assert_equal "$(running_n)" 3
  assert_equal "$(queued_n)" 2
}


@test "a round launches no more than DISPATCH_LAUNCH_FAIL_RUN before one start works, so a broken launch fails that many (ar-4554)" {
  five_items
  wt_counted 'echo "tmux: no server" >&2; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_failure
  assert_equal "$(grep -c 'kick: could not start queue item' <<<"$output")" 3
  assert_equal "$(grep -c '^wt new' "$NOTES_FIXTURE/calls.log")" 3
  assert_equal "$(queued_n)" 5
  # Negative control: launches that work fill the room in the rounds after the first.
  : > "$NOTES_FIXTURE/calls.log"
  wt_counted 'echo "game-agent-$k"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_equal "$(running_n)" 5
}
