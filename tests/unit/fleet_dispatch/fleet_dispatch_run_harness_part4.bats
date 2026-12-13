#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).

load 'fleet_dispatch_run_harness'


# 2026-11-21: trader tr-109 ran on razer-laptop with only the schedules-sync kubeconfig and failed Forbidden on freqtrade jobs (ar-5944).
@test "needs:cluster: an item tagged for the cluster login, or a research row of a cluster project, stays off every worker; the same item untagged is placed" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]' '[]'
  agent-queue add --project game --slug tag-cl --tags needs:cluster --priority urgent "Read the freqtrade jobs" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item tag-cl on razer-laptop'
  [ -n "$(qitem queued tag-cl)" ] || fail "the needs:cluster item left the queue: $output"
  # The wait names the cause.
  assert_output --partial 'it needs the cluster login (needs:cluster), which only this machine, the tools lease holder, has'
  # A hand start on the worker is refused with the reason, and the item stays queued.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item tag-cl --host razer-laptop
  assert_output --partial 'tag-cl stays queued: it needs the cluster login (needs:cluster), which only this machine, the tools lease holder, has'
  [ -n "$(qitem queued tag-cl)" ] || fail "the refused hand start moved the item: $output"
  # Negative control: the same item without the tag is placed on the worker.
  agent-queue set tag-cl tags="size/s" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item tag-cl on razer-laptop'
  # A research row of a cluster project is the same without the tag.
  agent-queue move tag-cl done --status ok >/dev/null
  export DISPATCH_CLUSTER_PROJECTS=game
  agent-queue add --project game --slug res-cl --from research:retro --priority urgent "Retro the cluster" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item res-cl on razer-laptop'
  [ -n "$(qitem queued res-cl)" ] || fail "the cluster research row left the queue: $output"
  # Positive control: the same research row of a project that is not cluster work, and a plain item, are placed.
  export DISPATCH_CLUSTER_PROJECTS=home-config
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item res-cl on razer-laptop'
}


# 2026-12-10: tr-608 named kubectl and a trader-db port-forward, carried no tag, and started on hp-victus, which has no kube context (ar-8830).
@test "needs:cluster by title: an untagged item that names the cluster tools stays off every worker, a plain title is placed, and a worker with the login takes it" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]' '[]'
  agent-queue add --project game --slug words-cl --priority urgent "Read the trader-db through kubectl --context home-k3s" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item words-cl on razer-laptop'
  [ -n "$(qitem queued words-cl)" ] || fail "the item that names the cluster tools left the queue: $output"
  assert_output --partial 'it needs the cluster login (needs:cluster), which only this machine, the tools lease holder, has'
  # Positive control: the same item with a plain title is placed on the worker.
  agent-queue move words-cl done --status ok >/dev/null
  agent-queue add --project game --slug plain-cl --priority urgent "Read the menu code" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item plain-cl on razer-laptop'
  # Another machine holds the login: the worker that is it takes the titled item.
  agent-queue move plain-cl done --status ok >/dev/null
  agent-queue add --project game --slug words-hl --priority urgent "Check the home-k3s ingress" >/dev/null
  export FLEET_LEASE_TOOLS_HOLDER=razer-laptop
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item words-hl on razer-laptop'
}
