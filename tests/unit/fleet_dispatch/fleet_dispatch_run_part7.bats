#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so each part fits one shard (ar-8486).

load 'run'

@test "a routed tier-3 item starts on codex --pr-only, and a claude lander merges it" {
  route_ready
  srcs codex:ok:5 reserve:ok:20
  agent-queue add --project game --slug ci-first --priority urgent "ci: the runner retries a dead batch" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item ci-first on codex'
  refute_output --partial 'tier 3 is past the unattended ceiling'
  # Headless, it starts PR-only: the merge waits on a review only claude can run (own_parked_pr's lander).
  assert_called 'Read ~/.claude/skills/one-shot/SKILL.md and follow it with --pr-only'
  assert_called 'agent-queue move ci-first review'
  assert_not_called 'merges only behind the red-fix gate'
}

@test "a pinned item starts on its harness in a pass, logged under eval, whoever else has room" {
  route_ready
  acct main:ok
  srcs codex:ok:5
  agent-queue add --project game --slug canary-codex --agent codex --priority urgent "canary: fix the menu" >/dev/null
  agent-queue set canary-codex model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item canary-codex on codex (sol), the harness it is pinned to'
  assert_called 'model-lane log --item canary-codex --task canary: fix the menu --lane eval --by human --picked sol --ran sol --harness codex'
  # NEGATIVE CONTROL (ar-10710): a headline with no type(area): prefix logs no role, never a guessed one
  assert_not_called '--role'
  f=$(qitem running canary-codex)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" routed)" 'codex '
  # A pinned item with no model is skipped with the reason, never a failed start on every pass.
  agent-queue add --project game --slug canary-bare --agent codex --priority urgent "canary: fix the map" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'queue item canary-bare has no source with room it may run on: codex: the item names no model: for it'
  refute_output --partial 'could not start queue item canary-bare'
  assert_equal "$(item_state canary-bare)" queued
  # An item that names no harness starts on the one its stage's worker names, by the definition alone, and
  # records it as a route, never a pin (stage_worker.rs).
  agent-queue add --project game --slug by-worker --priority urgent "fix(menu): sides overlap" >/dev/null
  # A role no dispatched session can be held to starts nothing, and the line names the key.
  factory_edit .
  echo ROLE_FAMILY_EXCLUDE=anthropic >> "$BATS_TEST_TMPDIR/agentctl/roles/build.role"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'queue item by-worker does not start'
  assert_output --partial 'role build sets ROLE_FAMILY_EXCLUDE'
  assert_equal "$(item_state by-worker)" queued
  factory_edit '.workers.builder |= (del(.floor) | .harness = "codex" | .model = "sol")'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item by-worker on codex (sol)'
  f=$(qitem running by-worker)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" routed)" 'codex codex'
}
