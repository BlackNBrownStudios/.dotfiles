#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 180 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'
load 'fleet_dispatch_run_harness_part2'


# A stacked item's worktree is cut here from its dependency's open PR head (stack_base), and a --host
# start refuses it with rc 2, which would fail the pass: plan phases chain through after:, so it stays here.
@test "a plan phase stacked on an open PR stays here; the same item unstacked goes to a worker" {
  run host_agent '{"slug": "p2", "plan": "p.md", "weight": "heavy", "stacked_on": "p1=o/r#7"}'
  assert_success
  assert_output ''
  run host_agent '{"slug": "p2", "plan": "p.md", "weight": "heavy"}'
  assert_output claude
}


# ar-5198, ar-7338: on 2026-12-02 razer-laptop read 0 of 15 while the workstation ran 57, because a pass kept
# a start here whenever this machine had room and a worker's free share did not beat it. Workers fill first.
@test "workers first: with room here and on the worker, the worker takes the start, whoever has more free room" {
  game_ready
  # The worker's share is 92 (its memory room over what the floor leaves): it takes the start while this machine has room.
  worker '0.5 16 1 50'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-menu on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game"
  # NEGATIVE CONTROL: the worker's memory full, the same item starts here.
  rm "$(qitem running fix-menu)"
  agent-queue add --project game --slug fix-menu2 --priority high "Fix the menu sides again" >/dev/null
  WORKER_MEM=$(mem_slots 0) worker '0.5 16 1 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item'
  refute_output --partial 'on razer-laptop'
}


# The work only this machine can do never reaches a worker, however idle: host_agent names no harness for it,
# so host_takers lists none, and the item starts here. A needs:cluster item reaches only the tools lease holder.
@test "workers first: a red, a needs:cluster item and a stacked one stay here; a plain item has a harness for a worker" {
  run host_agent '{"slug":"fix-menu","project":"game"}'
  assert_output claude
  run host_agent '{"slug":"fix-red","project":"game","tags":"red"}'
  assert_output ''
  run host_agent '{"slug":"fix-cl","project":"game","tags":"needs:cluster"}'
  assert_output ''
  # Unless another machine holds the tools lease, the cluster login's (ar-7584).
  FLEET_LEASE_TOOLS_HOLDER=razer-laptop run host_agent '{"slug":"fix-cl","project":"game","tags":"needs:cluster"}'
  assert_output claude
  FLEET_LEASE_TOOLS_HOLDER=none run host_agent '{"slug":"fix-cl","project":"game","tags":"needs:cluster"}'
  assert_output ''
  # A red that needs that login goes there too: here it could never start (ar-7312, ar-4554).
  FLEET_LEASE_TOOLS_HOLDER=razer-laptop run host_agent '{"slug":"fix-rcl","project":"game","tags":"red needs:cluster"}'
  assert_output claude
  FLEET_LEASE_TOOLS_HOLDER=razer-laptop run host_agent '{"slug":"fix-red","project":"game","tags":"red"}'
  assert_output ''
  # With no FLEET_LEASE_TOOLS_HOLDER the sandbox's fleet-lease stub says this machine holds the tools lease: the red stays here.
  run host_agent '{"slug":"fix-rcl","project":"game","tags":"red needs:cluster"}'
  assert_output ''
  run host_agent '{"slug":"fix-st","project":"game","stacked_on":"p1=o/r#7"}'
  assert_output ''
}


@test "with room here and no roster, a pass starts here and asks no worker" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game"
  assert_not_called 'wt new --host'
  assert_not_called 'ssh'
}


@test "room_share is the lesser of the memory share and CPU headroom, each start not yet in the load charged" {
  export MAX_LOAD=0.7 DISPATCH_START_LOAD=1
  # 16 cores x 0.7 = 11.2 of capacity, load 2.8 leaves 75; the memory share 50 is less.
  run room_share 50 2.8 16
  assert_output 50
  # CPU headroom is the least: load 8.4 of 11.2 leaves 25.
  run room_share 90 8.4 16
  assert_output 25
  # Memory with no room leaves none, however idle the CPU.
  run room_share 0 0 16
  assert_output 0
  # Two starts not yet in the load take 2 of the 8.4 load 2.8 leaves: 57.
  run room_share 100 2.8 16 0 2
  assert_output 57
}


# 2026-11-12: the classifier's key sat in an over-budget gateway team, every verdict fell back to opus,
# and the cache kept those for the rest of the day, so free harnesses stayed off work after it was fixed.
@test "a fallback verdict is kept only for its TTL, so a later pass asks model-lane again; a real one is kept all day" {
  lane_cache fix-a '{"lane": "opus", "by": "fallback", "why": "llm unavailable (HTTP 429)", "candidates": [{"harness": "claude", "model": "opus", "fit": 0}]}'
  lane_cache fix-b '{"lane": "sonnet", "by": "llm", "candidates": [{"harness": "claude", "model": "sonnet", "fit": 0}]}'
  run lane_cached fix-a
  assert_output --partial '"by":"fallback"'
  LANE_FALLBACK_TTL=0 run lane_cached fix-a
  assert_output ''
  LANE_FALLBACK_TTL=0 run lane_cached fix-b
  assert_output --partial '"by":"llm"'
  # A fallback row from before the TTL has no cached_at, so it is already past it.
  printf '%s\tfix-c\t%s\n' "$(date +%F)" '{"lane":"opus","by":"fallback"}' >>"$LANE_CACHE"
  run lane_cached fix-c
  assert_output ''
}


# The class mix as a pass sees it (plan can-we-move-our-mellow-sphinx P4): three features started
# today, an older feature and the human's newer ask queued. The pass takes agent-queue's order.
@test "run starts the starved class first while the mix is on: the human's ask over an older feature; off, the older one (plan P4)" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_PER_PASS=1 DISPATCH_LOW_WATER=0 AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)"
  mkdir -p "$AGENT_QUEUE_DIR/done/$today"
  for i in 1 2 3; do
    printf 'slug: df%s\nproject: game\npriority: high\nfrom: shepherd\nqueued: %sT00:00:00Z\nstarted: %sT00:30:00Z\nstatus: ok\nfinished: %sT01:00:00Z\n---\nfeature %s\n' \
      "$i" "$today" "$today" "$today" "$i" > "$AGENT_QUEUE_DIR/done/$today/x-df$i.md"
  done
  agent-queue add --project game --from shepherd --slug old-feat "an older feature"
  agent-queue add --project game --slug asked "the human's ask"
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued old-feat)"
  # NEGATIVE CONTROL: the mix off is the queue's age order
  jq '.on = false' "$REPO_ROOT/.config/fleet-dispatch/classes.json" > "$AGENT_QUEUE_CLASSES"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'would start queue item old-feat'
  refute_output --partial 'would start queue item asked'
  jq '.on = true' "$REPO_ROOT/.config/fleet-dispatch/classes.json" > "$AGENT_QUEUE_CLASSES"
  run agent-queue mix --json
  [ "$(jq -c '[.starved, (.classes[] | select(.name == "feature") | .started)]' <<<"$output")" = '[["requested"],3]' ]
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: asked'
  [ -n "$(qitem running asked)" ] && [ -n "$(qitem queued old-feat)" ] || fail "the pass did not start the starved class's item"
}


# 2026-11-18: the free keys (go, nim, ocfree) sat at 0% used while every pass ran over the pace
# target: no trainee row started, so none was reviewed or promoted.
@test "trainee floor: past the pace target a trainee with a free slot starts a queued row it takes, then stops when its source has no room; candidates [] is off" {
  trainee_ready
  srcs go:ok:0.1 codex:reserve:5   # codex without room: an item routed to it would start past the target (other_source_start)
  export ACCT_FLEET_CAP=6 DISPATCH_RED_FLOOR=0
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
  export ACCT_FLEET_CAP=6 DISPATCH_RED_FLOOR=0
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
