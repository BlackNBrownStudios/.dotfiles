#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 97 (main run 50337005474's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'
load 'fleet_dispatch_run_harness_part2'


# ar-5198, ar-7338: on 2026-12-02 razer-laptop read 0 of 15 while the workstation ran 57, because a pass kept
# a start here whenever this machine had room and a worker's free share did not beat it. Workers fill first.
@test "workers first: with room here and on the worker, the worker takes the start, whoever has more free room" {
  run_room 1
  game_ready
  : > "$NOTES_FIXTURE/rows.game.human"   # no board row: the items under test are the pass's only starts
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




@test "with room here and no roster, a pass starts here and asks no worker" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game"
  assert_not_called 'wt new --host'
  assert_not_called 'ssh'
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


# ar-10896: a new fit (codex:astra, #613) never reached an item whose verdict the day's cache already held.
@test "a lanes.yaml or harnesses.json change drops every cached verdict; an unchanged config keeps them" {
  export MODEL_LANE_YAML="$BATS_TEST_TMPDIR/lanes.yaml"
  printf 'lanes: [a]\n' > "$MODEL_LANE_YAML"
  printf '{"harnesses": {}}\n' > "$HARNESSES"
  lane_cache fix-a '{"lane": "sonnet", "by": "llm", "candidates": [{"harness": "claude", "model": "sonnet", "fit": 0}]}'
  run lane_cached fix-a
  assert_output --partial '"by":"llm"'
  printf 'lanes: [a, b]\n' > "$MODEL_LANE_YAML"
  run lane_cached fix-a
  assert_output ''
  lane_cache fix-a '{"lane": "sonnet", "by": "llm", "candidates": []}'
  run lane_cached fix-a
  assert_output --partial '"by":"llm"'
  printf '{"harnesses": {"codex": {}}}\n' > "$HARNESSES"
  lane_cache fix-b '{"lane": "opus", "by": "llm", "candidates": []}'
  run lane_cached fix-a
  assert_output ''
  run lane_cached fix-b
  assert_output --partial '"by":"llm"'
}


# The class mix as a pass sees it (plan can-we-move-our-mellow-sphinx P4): three features started
# today, an older feature and the human's newer ask queued. The pass takes agent-queue's order.
@test "run starts the starved class first while the mix is on: the human's ask over an older feature; off, the older one (plan P4)" {
  run_room 1
  project game beta "$SANDBOX/repos/game"
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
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
