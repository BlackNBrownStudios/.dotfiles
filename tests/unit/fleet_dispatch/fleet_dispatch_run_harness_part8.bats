#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 71 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'fleet_dispatch_run_harness'


# 2026-12-05: razer-laptop held the fleet lease with only the fleet-read kubeconfig and started a needs:cluster after-deploy item (ar-7584).
@test "needs:cluster where another machine holds the tools lease: it waits while no holder is known, a start here is refused, and a pass places it on the holder" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  worker '2.0 16 1 50' true '[]' '[]'
  agent-queue add --project game --slug tag-cl --tags needs:cluster --priority urgent "Read the freqtrade jobs" >/dev/null
  export FLEET_LEASE_TOOLS_HOLDER=none
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item tag-cl'
  [ -n "$(qitem queued tag-cl)" ] || fail "the needs:cluster item left the queue with no tools lease holder: $output"
  assert_output --partial 'no machine is known to hold the tools lease'
  export FLEET_LEASE_TOOLS_HOLDER=razer-laptop
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item tag-cl
  assert_output --partial 'tag-cl stays queued: it needs the cluster login (needs:cluster), which only razer-laptop, the tools lease holder, has'
  [ -n "$(qitem queued tag-cl)" ] || fail "the refused start here moved the item: $output"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item tag-cl on razer-laptop'
}


# 2026-12-09: hp-victus took the lander of ar-8370 (PR 5194, which changes .github/workflows) and GitHub refused its merge-up push; tr-606 hit the same (ar-8572).
@test "needs:workflow-scope: a row whose PR changes .github/workflows is skipped by a worker and this machine when no gh token there has the workflow scope" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  export WORKFLOW_SCOPE_FILE="$SANDBOX/gh-workflow-scope"
  stub gh 'printf "HTTP/2.0 200 OK\r\nX-OAuth-Scopes: gist, read:org, repo\r\n\r\n{}\n"'
  worker '2.0 16 1 50' true '[]' '[]'
  agent-queue add --project game --slug wf-pr --tags needs:workflow-scope --priority urgent "Land the workflow PR" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item wf-pr'
  [ -n "$(qitem queued wf-pr)" ] || fail "the item left the queue with no scoped host: $output"
  assert_output --partial 'workflow scope: wf-pr (its work may change .github/workflows (needs:workflow-scope)'
  # Negative control: the same item untagged is placed (here, which has room).
  agent-queue set wf-pr tags="size/s" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item wf-pr'
}
