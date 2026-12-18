#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 148 (main run 50337005474's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'
load 'fleet_dispatch_run_harness_part2'


# 2026-11-18: the free keys (go, nim, ocfree) sat at 0% used while every pass ran over the pace
# target: no trainee row started, so none was reviewed or promoted.
@test "trainee floor: past the pace target a trainee with a free slot starts a queued row it takes, then stops when its source has no room; candidates [] is off" {
  trainee_ready
  srcs go:ok:0.1 codex:reserve:5   # codex without room: an item routed to it would start past the target (other_source_start)
  export ACCT_FLEET_CAP=6
  fleet_state 8
  agent-queue add --project game --slug p --priority high "plain p" >/dev/null
  agent-queue add --project game --slug t-one --priority low --tags tier1 "Fix the menu title #pts/1" >/dev/null
  # Negative control first: no candidates, the floor says it is shut, and the full fleet starts nothing.
  TRAINEE_LANE='{"candidates":[],"points":1}' run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: shut, lanes.yaml has no trainee: lane'
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'opencode run'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started queue item t-one on gotrain \((glm|kimi)\), a trainee run .*, on the trainee floor \(lanes.yaml trainee:, a free slot\)'
  refute_output --partial 'started queue item p'
  # t-one holds go's one slot now (claude-acct room --source counts it): the next pass starts no trainee row and says why.
  src_shut go 'go: its 1 live sessions are all it takes (max_live 1)'
  agent-queue add --project game --slug t-two --priority low --tags tier1 "Fix the menu label #pts/1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: gotrain: go: its 1 live sessions are all it takes (max_live 1)'
  refute_output --partial 'started queue item t-two'
  # t-one's run ends and its diff waits for review, which claude-acct counts no live item: go has room, so t-two starts beside it.
  agent-queue move t-one review >/dev/null
  rm "$NOTES_FIXTURE/src.go"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'started queue item t-two on gotrain \((glm|kimi)\), a trainee run .*, on the trainee floor'
}


# 2026-11-19: "trainee floor: shut, infra: k3s domain red" on every pass while the gateway, the trainee's
# only cluster dependency, answered (ar-3699).
@test "trainee floor: a red k3s cluster does not shut it while the gateway answers; a down gateway does; a plain start goes on, cluster work waits" {
  trainee_ready
  srcs go:ok:0.1 codex:reserve:5
  export ACCT_FLEET_CAP=6
  fleet_state 8
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
  agent-queue add --project game --slug t-one --priority low --tags tier1 "Fix the menu title #pts/1" >/dev/null
  # Negative control first: the gateway is not ready, so the floor is shut on both, and says so.
  stub curl 'echo "{\"status\":\"unhealthy\",\"db\":\"Not connected\"}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: shut, infra: k3s nodes red, and the gateway is not ready (https://gw.test/health/readiness: unhealthy, Not connected)'
  assert_not_called 'opencode run'
  stub curl 'exit 7'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: shut, infra: k3s nodes red, and the gateway is not ready (https://gw.test/health/readiness: no answer)'
  # The gateway answers: the trainee starts; with no diff waiting, the batch-review line stays quiet.
  gateway_up
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'curl -sS -f -m 10 https://gw.test/health/readiness'
  refute_output --partial 'the batch review (claude) waits'
  assert_output --regexp 'started queue item t-one on gotrain \((glm|kimi)\), a trainee run .*, on the trainee floor'
  # A plain game item is judged on its route, not the red cluster; a home-config one, cluster work, waits on it (ar-4889).
  agent-queue move t-one done --status ok >/dev/null
  fleet_state 0
  project home-config beta "$SANDBOX/repos/home-config"
  agent-queue add --project home-config --slug hc --priority high "fix the cluster janitor" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'queue item fix-menu has no source with room it may run on'
  assert_output --partial 'cluster for home-config: hc (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS))'
  refute_output --partial 'fix-menu (infra: k3s nodes red'
  refute_output --partial 'started queue item hc'
  [ -n "$(qitem queued hc)" ] || fail "the home-config item left the queue on a red cluster"
}
