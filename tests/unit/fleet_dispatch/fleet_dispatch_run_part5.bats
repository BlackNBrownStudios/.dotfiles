#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).

load 'run'


# The model-lane stub runs just before the pass's launch: here it is another start that took the head.
@test "an item another start took between the pick and the launch is not FAILED, and the pass goes on" {
  two_items
  stub model-lane '[ "$1" != trainee ] && [ -n "$(ls "$AGENT_QUEUE_DIR/queued" | grep fix-game)" ] && agent-queue move fix-game running >/dev/null; echo "{}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-game was started by another start'
  assert_output --partial 'started queue item fix-app'
  refute_output --partial 'could not start'
  assert_equal "$(outcome)" WORKED
}


# ar-8533: an item back in the queue while a Claude conversation of its own still runs is not picked (runnable), and
# one that goes live between the pick and the launch is refused there, no failed launch: the pass goes on to the next.
@test "a pass leaves out an item still live in a Claude conversation of its own and starts the next; one live after the pick is no failed launch (ar-8533)" {
  two_items
  agent-queue bump fix-game urgent >/dev/null
  agent-queue claim fix-game --sid conv-idle >/dev/null
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"conv-idle"}' "$$" > "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'fix-game'
  assert_output --partial 'started queue item fix-app'
  assert_equal "$(outcome)" WORKED
  [ -n "$(qitem queued fix-game)" ] || fail "the live item left the queue"
  # Live only after the pick: the model-lane stub runs just before the launch, and writes the conversation's record then.
  rm "$HOME/.claude/sessions/$$.json"
  agent-queue add --project app --slug fix-app-2 --priority low "fix the app again" >/dev/null
  stub model-lane '[ "$1" = trainee ] || printf "{\"pid\":%s,\"sessionId\":\"conv-idle\"}" "'"$$"'" > "$HOME/.claude/sessions/'"$$"'.json"; echo "{}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'start: fix-game is still live in Claude conversation conv-idle'
  refute_output --partial 'could not start'
  [ -n "$(qitem queued fix-game)" ] || fail "the item refused at its launch left the queue"
}


# ar-8741: runnable leaves out an item whose hold:<resource> is pending, but a pass picks before it launches. A hold
# that went pending in between (hold:ar-8003-landings, 2026-12-09) made the pass FAILED, and fleet-liveness pages on
# a FAILED last-outcome (agentctl liveness). It is a planned wait: the item stays queued and the pass goes on.
@test "an item whose agent-hold goes pending between the pick and the launch waits, and the pass is not FAILED (ar-8741)" {
  # The real agent-hold, in this test's HOME: the sandbox's stub holds nothing.
  stub agent-hold 'exec "'"$REPO_ROOT"'/.local/bin/agent-hold" "$@"'
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  agent-queue add --project game --slug fix-game --priority high --tags hold:ar-8003-landings "fix the game" >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  stub model-lane '[ "$1" = trainee ] || agent-hold claim ar-8003-landings --by landings "land ar-8003" >/dev/null; echo "{}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'start: fix-game waits on hold:ar-8003-landings'
  assert_output --partial 'queue item fix-game waits on its hold'
  assert_output --partial 'started queue item fix-app'
  refute_output --partial 'could not start'
  assert_equal "$(outcome)" WORKED
  [ -n "$(qitem queued fix-game)" ] || fail "the held item left the queue"
  # The held item alone: nothing starts, and the pass is still not FAILED.
  agent-hold release ar-8003-landings --by landings >/dev/null
  agent-queue move fix-app done --status ok >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-game waits on its hold'
  refute_output --partial 'could not start'
  assert_equal "$(outcome)" NOOP
  assert_output --partial '1 queue item(s) this pass picked wait on a hold set after the pick'
  [ -n "$(qitem queued fix-game)" ] || fail "the held item left the queue"
}
