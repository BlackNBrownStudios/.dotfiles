#!/usr/bin/env bats
# fleet-dispatch, the pass's one read of the runnable queue (pass_queue, ar-10502): it is read once a pass, again
# only once a start or a promote changed it, and a read that fails is said by every reader, never taken for an empty queue.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 18 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'
bats_require_minimum_version 1.5.0

# queue_wrap <fail: 0|1> -- agent-queue as the sandbox has it, with each `list ... --state queued` logged to
# list.calls and, with 1, failing as a locked queue does; every other call goes through.
queue_wrap() {
  local real="$SANDBOX/bin/agent-queue.real"
  [ -e "$real" ] || cp -P "$SANDBOX/bin/agent-queue" "$real"
  stub agent-queue "if [ \"\$1\" = list ] && [[ \" \$* \" == *' queued '* ]]; then echo list >> '$NOTES_FIXTURE/list.calls'; [ $1 = 0 ] || { echo 'agent-queue: the queue is locked by another writer' >&2; exit 1; }; fi; exec '$real' \"\$@\""
}
list_calls() { grep -c . "$NOTES_FIXTURE/list.calls" 2>/dev/null || true; }

@test "pass_queue: one read serves the pass until a start drops it, and a failed read leaves nothing cached" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-menu --priority high --tags requested "Fix the menu" >/dev/null
  queue_wrap 0
  unset NEXT_QUEUED
  queued_items >/dev/null
  assert_equal "$(queue_depth)" 1
  assert_equal "$(item_tag_depth requested)" 1
  assert_equal "$(list_calls)" 1
  # A start drops the read (start_round_one): the next reader reads the queue again.
  unset NEXT_QUEUED
  assert_equal "$(queue_depth)" 1
  pass_queue
  assert_equal "$(list_calls)" 3
  # A read that fails drops the cache, so no later reader takes the old read or an empty one for the queue.
  queue_wrap 1
  unset NEXT_QUEUED
  run pass_queue
  assert_failure
  run queued_items
  assert_failure
  assert_output --partial 'runnable: agent-queue list failed'
}

@test "head_skip, queue_depth, item_tag_depth, class_gap, preempt_items, headroom and trainee-pool say a failed queue read, never an empty queue" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  # Control: while the read works, the readers see the item.
  run queue_depth
  assert_success
  assert_output 1
  TARGET=2 DISPATCH_PREEMPT=1 run preempt_items
  assert_success
  assert_output --partial now-one
  queue_wrap 1
  unset NEXT_QUEUED
  run head_skip state
  assert_failure
  assert_output --partial "head_skip: the queue's runnable items could not be read, so no item is marked held on state"
  run queue_depth
  assert_failure
  assert_output --partial "queue_depth: the queue's runnable items could not be read"
  run item_tag_depth requested
  assert_failure
  assert_output --partial "item_tag_depth: the queue's runnable items could not be read"
  agent-queue() { [ "$1" = mix ] && { echo '{"on":true,"classes":[{"name":"requested","min_live":2}]}'; return 0; }; command agent-queue "$@"; }
  run class_gap requested requested
  assert_failure
  refute_output 2
  unset -f agent-queue
  TARGET=2 DISPATCH_PREEMPT=1 run preempt_items
  assert_failure
  assert_output --partial "preempt_items: the queue's runnable items could not be read"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --live --json
  assert_failure
  assert_output --partial "headroom: the queue's runnable items could not be read"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_failure
  assert_output --partial "trainee pool: the queue's runnable items could not be read"
}

@test "head_skip: a hold stamp it cannot write is no failed queue read" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu" >/dev/null
  item_skip() { return 1; }
  run head_skip units
  assert_success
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
  export ACCT_FLEET_CAP=6 DISPATCH_LOW_WATER=0
  fleet_state 0
  agent-queue add --project game --slug t-one --priority low --tags tier1 "Fix the menu title #pts/1" >/dev/null
  queue_wrap 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "trainee floor: the queue's runnable items could not be read"
  refute_output --partial 'no queued or board row is one it takes'
  assert_equal "$(outcome)" FAILED
}
