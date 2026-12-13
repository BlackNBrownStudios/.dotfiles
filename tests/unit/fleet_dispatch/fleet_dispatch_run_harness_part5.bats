#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).

load 'fleet_dispatch_run_harness'


@test "trainee: a #pts/1 tier-1 row starts on a sandboxed trainee while no account has room; a #pts/2 or tier-2 row does not, and a full trainee falls through" {
  trainee_ready
  # Two points: past the lane's ceiling, so it takes the verdict's own fit.
  agent-queue add --project game --slug t-two --priority urgent --tags tier1 "Fix the menu label #pts/2" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t-two on codex (sol), routed by model-lane'
  assert_not_called 'opencode run'
  # Tier 2, and an unpointed row: the reason is the trainee check's own.
  agent-queue add --project game --slug t-tier2 --priority low --tags tier2 "Fix the save label #pts/1" >/dev/null
  run trainee_why "$(agent-queue show t-tier2 --json)" gotrain
  assert_failure; assert_output 'it is tier 2, and a trainee takes tier 1 only'
  run trainee_why "$(agent-queue show fix-menu --json)" gotrain
  assert_failure; assert_output 'it carries no #pts/N'
  # One point at tier 1: the trainee takes it ahead of the verdict, on the Claude hold, and is stamped.
  agent-queue add --project game --slug t-one --priority urgent --tags tier1 "Fix the menu title #pts/1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'started queue item t-one on gotrain \((glm|kimi)\), a trainee run \(lanes.yaml trainee:\) a batch review lands or sends back while'
  f=$(qitem running t-one)
  [[ "$(qfield "$f" trainee)" =~ ^gotrain:(glm|kimi)$ ]] || fail "no trainee stamp: $(cat "$f")"
  assert_equal "$(qfield "$f" agent)" gotrain
  assert_called 'srt --settings'
  assert_called 'fleet-dispatch trainee-review t-one'
  assert_not_called 'fleet-bench canary'
  assert_called '--lane trainee --by rule'
  # t-one takes go's last slot (claude-acct counts every item live on the source), so the next one-point
  # row takes the verdict's fit.
  src_shut go 'go: its 1 live sessions are all it takes (13 rpm over 13 a run)'
  agent-queue add --project game --slug t-one-b --priority urgent --tags tier1 "Fix the menu footer #pts/1" >/dev/null
  run trainee_why "$(agent-queue show t-one-b --json)" gotrain
  assert_failure; assert_output 'gotrain: go: its 1 live sessions are all it takes (13 rpm over 13 a run)'
  # A rejected row is redone on claude, so it is no item on go, though its trainee: stays.
  "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-one --why 'redo on claude' >/dev/null
  agent-queue move t-one running >/dev/null
  assert_equal "$(qfield "$(qitem running t-one)" agent)" claude
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t-one-b on codex (sol), routed by model-lane'
}


# 2026-11-26: ar-5957's trainee run ended on a provider refusal; requeued with agent: and routed: its trainee,
# every pass routed it to claude and the start relaunched the trainee from agent:, failing the pass (ar-5747).
@test "trainee: a requeued trainee item whose agent: is its routed: record starts on claude; a pin with no routed: stays on its harness" {
  trainee_ready
  acct "main:ok:/home/u/.claude:"
  agent-queue add --project game --slug t-redo --priority urgent --tags tier1 "Fix the menu title #pts/1" >/dev/null
  agent-queue set t-redo agent=gotrain routed=gotrain model=glm trainee=gotrain:glm provider_tries=1 >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'could not start queue item t-redo'
  assert_output --partial 'started queue item t-redo'
  assert_equal "$(qfield "$(qitem running t-redo)" agent)" claude
  assert_equal "$(qfield "$(qitem running t-redo)" routed)" ''
  assert_not_called 'opencode run'
  # Negative control: the same item with no routed: is a pin, so a hand start keeps gotrain and refuses it there.
  agent-queue move t-redo queued >/dev/null
  agent-queue set t-redo agent=gotrain model=glm >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item t-redo
  assert_output --partial 'start: gotrain runs in a sandbox that sees its worktree alone'
  assert_not_called 'opencode run'
}
