#!/usr/bin/env bats
# fleet-dispatch kick: the fast start-only path an event runs. It starts what is already queued under the
# pass's own gates and room, and does none of the pass's slow work. One of the tests/unit/fleet_dispatch/*.bats
# files; the fixtures and setup they share are in common.bash beside it.

load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'


@test "kick starts a queued item on a detached session and leaves the pass's own work alone" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'started game-agent-1'
  assert_output --partial 'kick: started queue item'
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game"
  [ -n "$(qitem running mine)" ] || fail "the queued item is not running"
  # No reap, triage, judge or board fill: the board row stays a row, and nothing is published as a pass's outcome.
  assert_not_called 'judge called'
  assert_not_called 'fleet-triage triage'
  [ -z "$(qitem queued gm-1)$(qitem running gm-1)" ] || fail "kick filled the queue from the board"
  [ -z "$(outcome)" ] || fail "kick published an outcome: $(outcome)"
  [ ! -e "$FLEET_DISPATCH_DIR/.kick" ] || fail "kick left its mark on the lock"
}


@test "kick starts no more than the room" {
  two_items
  export ACCT_FLEET_CAP=1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  [ -n "$(qitem running fix-game)" ] || fail "the first item did not start"
  [ -n "$(qitem queued fix-app)" ] || fail "kick started past its room"
}


@test "kick over an empty queue starts nothing and promotes no board row" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: nothing queued to start'
  assert_not_called 'wt new'
  assert_not_called 'judge called'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null)" ] || fail "kick promoted a board row"
}


@test "kick stands down while a pass holds the lock, and starts nothing twice" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  mkdir -p "$FLEET_DISPATCH_DIR"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: a pass is in its start phase'
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "kick moved the item while a pass held the lock"
}


@test "kick starts beside a pass outside its start phase, and never beside one whose mark names no live pass (ar-5069)" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  mkdir -p "$FLEET_DISPATCH_DIR"
  # negative control: a mark left by a killed pass names a pid that is no fleet-dispatch (this shell)
  echo "$$" > "$FLEET_DISPATCH_DIR/.beside-open"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: a pass is in its start phase'
  [ -n "$(qitem queued mine)" ] || fail "kick started beside a pass in its start phase"
  # One kick at a time beside a pass: a second stands down while the first holds .beside (ar-5773 /code-review high).
  run flock "$FLEET_DISPATCH_DIR/.beside" flock "$FLEET_DISPATCH_DIR/.lock" bash -c 'echo $$ > "$1/.beside-open"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_success
  assert_output --partial 'kick: another kick is starting beside the pass'
  [ -n "$(qitem queued mine)" ] || fail "a second kick started beside the pass"
  # The next pass waits for a kick still starting beside the last one, and stands down past KICK_WAIT_S.
  KICK_WAIT_S=0 run flock "$FLEET_DISPATCH_DIR/.beside" "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'a kick is still starting beside the last pass'
  [ -n "$(qitem queued mine)" ] || fail "a pass started beside a kick"
  # The holder's mark names a live fleet-dispatch: the kick itself, exec'd under the held lock.
  run flock "$FLEET_DISPATCH_DIR/.lock" bash -c 'echo $$ > "$1/.beside-open"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_success
  assert_output --partial 'kick: started queue item'
  [ -n "$(qitem running mine)" ] || fail "kick did not start beside a pass outside its start phase"
  [ ! -e "$FLEET_DISPATCH_DIR/.kick" ] || fail "a kick that holds no lock left the lock's mark"
}


@test "a kick during a pass's reap and triage starts beside it, and the pass counts that start against its own room (ar-6547)" {
  two_items
  export ACCT_FLEET_CAP=1 REPO_ROOT
  # The pass's triage runs a kick, as a wake during its reap and triage would.
  stub fleet-triage '[ "${1:-}" = triage ] || exit 0
[ -e "$FLEET_DISPATCH_DIR/.beside-open" ] && echo open > "$NOTES_FIXTURE/triage-mark"
"$REPO_ROOT/.local/bin/fleet-dispatch" kick > "$NOTES_FIXTURE/triage-kick" 2>&1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ "$(cat "$NOTES_FIXTURE/triage-mark" 2>/dev/null)" = open ] || fail "the pass did not open the window before its starts"
  run cat "$NOTES_FIXTURE/triage-kick"
  assert_output --partial 'kick: started queue item'
  [ -n "$(qitem running fix-game)" ] || fail "the kick during the pass's triage did not start"
  # The fleet state document predates the kick's start: the pass counts it live, so it starts past no target.
  [ -n "$(qitem queued fix-app)" ] || fail "the pass started past the pace target beside the kick's start"
  [ ! -e "$FLEET_DISPATCH_DIR/.beside-open" ] || fail "the pass left its window open"
}
