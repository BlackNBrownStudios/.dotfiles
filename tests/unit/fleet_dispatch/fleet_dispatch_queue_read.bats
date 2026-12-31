#!/usr/bin/env bats
# fleet-dispatch, the pass's one read of the runnable queue (passreads.rs pass_queue, ar-10502): it is read once a pass, again
# only once a start or a promote changed it, and a read that fails is said by every reader, never taken for an empty queue.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'
bats_require_minimum_version 1.5.0

# queue_wrap <fail: 0|1> -- agent-queue as the sandbox has it, with each `list ... --state queued,held` logged to
# list.calls and, with 1, failing as a locked queue does; every other call goes through.
queue_wrap() {
  local real="$SANDBOX/bin/agent-queue.real"
  [ -e "$real" ] || cp -P "$SANDBOX/bin/agent-queue" "$real"
  stub agent-queue "if [ \"\$1\" = list ] && [[ \" \$* \" == *' queued,held '* ]]; then echo list >> '$NOTES_FIXTURE/list.calls'; [ $1 = 0 ] || { echo 'agent-queue: the queue is locked by another writer' >&2; exit 1; }; fi; exec '$real' \"\$@\""
}

@test "headroom and trainee-pool say a failed queue read, never an empty queue" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  queue_wrap 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --live --json
  assert_failure
  assert_output --partial "headroom: the queue's runnable items could not be read"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_failure
  assert_output --partial "trainee pool: the queue's runnable items could not be read"
}

@test "a pass whose queue read fails ends FAILED and starts nothing; with the read back, it starts the item" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  queue_wrap 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "the queue's runnable items could not be read"
  assert_not_called 'wt new'
  assert_equal "$(outcome)" FAILED
  # Negative control: the same pass with the read working starts fix-menu.
  queue_wrap 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game"
  [ -n "$(qitem running fix-menu)" ] || fail "fix-menu did not start once the queue read worked"
}

@test "trainee floor: a queue read that fails ends the pass FAILED, never a floor with no queued row to take" {
  trainee_ready
  run_room 6
  agent-queue add --project game --slug t-one --priority low --tags tier1 "Fix the menu title #size/s" >/dev/null
  queue_wrap 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "trainee floor: the queue's runnable items could not be read"
  refute_output --partial 'no queued or board row is one it takes'
  assert_equal "$(outcome)" FAILED
}

@test "runnable: a pass's active snapshot (ACTIVE_SNAP) is read as the active items, not as a closed descriptor" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-menu --priority high --tags requested "Fix the menu" >/dev/null
  ACTIVE_SNAP=''
  run runnable
  assert_success
  assert_equal "$(grep -c fix-menu <<<"$output")" 1
  # NEGATIVE CONTROL: with no snapshot the op reads the active items itself and answers the same
  unset ACTIVE_SNAP
  run runnable
  assert_success
  assert_equal "$(grep -c fix-menu <<<"$output")" 1
}
