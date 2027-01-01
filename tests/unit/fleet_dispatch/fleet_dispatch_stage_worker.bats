#!/usr/bin/env bats
# A start runs on the worker its stage names in the factory definition (docs/factory.md, "How a worker is
# applied"): each test changes the definition alone and reads what dispatch started.

load 'run'

# A queued item, a model-lane that answers sonnet, and a wt that records the launch.
worker_ready() {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"sonnet\",\"by\":\"rule\",\"model\":\"sonnet\",\"dispatch_model\":\"sonnet\"}" ;; log) echo run-8 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
}

hand_start() {
  AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}' run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu "$@"
}

@test "the floor a start asks model-lane for is its worker's" {
  worker_ready
  factory_edit '.workers.builder.floor = "opus"'
  hand_start
  assert_success
  assert_called 'model-lane classify Fix the menu sides --floor opus'
  assert_not_called '--floor sonnet'
}

@test "a worker with no floor passes none" {
  worker_ready
  factory_edit 'del(.workers.builder.floor)'
  hand_start
  assert_success
  assert_called 'model-lane classify Fix the menu sides'
  assert_not_called '--floor'
}

@test "a round and its start run the worker's model and effort, and record no pin" {
  worker_ready
  factory_edit '.workers.builder |= (del(.floor) | .model = "haiku" | .effort = "low")'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude --model haiku'
  assert_called '--effort low'
  assert_not_called 'model-lane classify'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model)/$(qfield "$f" pin)" 'haiku/'
}

@test "--model and the item's own model win over the worker's" {
  worker_ready
  factory_edit '.workers.builder |= (del(.floor) | .model = "haiku")'
  agent-queue set fix-menu model=opus >/dev/null
  hand_start
  assert_success
  assert_called 'claude --model opus'
  assert_not_called 'claude --model haiku'
}

@test "a round starts an item on the harness its worker names, recorded as a route" {
  route_ready
  acct main:ok
  srcs codex:ok:5
  factory_edit '.workers.builder |= (del(.floor) | .harness = "codex" | .model = "sol")'
  agent-queue add --project game --slug fix-menu --priority urgent "fix(menu): sides overlap" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-menu on codex (sol)'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" agent)/$(qfield "$f" routed)" 'codex/codex'
}

@test "the tools a worker's role denies are denied to the session" {
  worker_ready
  factory_edit .
  sed -i 's/^ROLE_BASH=yes/ROLE_BASH=no/' "$BATS_TEST_TMPDIR/agentctl/roles/build.role"
  hand_start
  assert_success
  run grep -E 'claude .*--disallowedTools [^ ]*Bash' "$NOTES_FIXTURE/calls.log"
  assert_success
}

@test "a definition that does not load starts nothing, by hand or in a round, and names its fault" {
  worker_ready
  factory_edit '.workers.builder.harness = "nope"'
  hand_start
  assert_failure
  assert_output --partial 'fix-menu does not start'
  assert_output --partial 'no harness "nope"'
  assert_equal "$(item_state fix-menu)" queued
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'no harness "nope"'
  assert_equal "$(item_state fix-menu)" queued
  assert_not_called 'claude --model'
}
