#!/usr/bin/env bats
# The second half of fleet_dispatch_run_harness.bats (see its header), split so CI shards can spread them (ar-5740).
# The setup and fixtures both use are in fleet_dispatch_run_harness.bash beside it.
# shard-seconds: 165 (measured, main run 45582720158; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'

@test "direct: a pair model-lane promoted for the class runs a tier-1 row of any #pts in its sandbox and lands it, logged under lane trainee; the trainee offer leaves it out" {
  trainee_ready
  export LANE=opus
  # Negative control: unpromoted, a three-point row is past the trainee lane and no fit the sandbox takes.
  agent-queue add --project game --slug d-big --priority urgent --tags tier1 "Fix the menu layout #pts/3" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item d-big on codex (sol), routed by model-lane'
  assert_not_called 'opencode run'
  # Promoted: the same kind of row runs direct on the pair, stamped direct: and not trainee:.
  export LANE_PROMOTED=gotrain:glm
  agent-queue add --project game --slug d-two --priority urgent --tags tier1 "Fix the menu border #pts/3" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item d-two on gotrain (glm), a direct run (model-lane promoted it for the class) it lands on CI with no review'
  f=$(qitem running d-two)
  assert_equal "$(qfield "$f" direct)" gotrain:glm
  assert_equal "$(qfield "$f" trainee)" ''
  assert_called 'srt --settings'
  assert_called 'fleet-dispatch direct-land d-two'
  assert_not_called 'fleet-dispatch trainee-review d-two'
  assert_called '--lane trainee --by rule'
  # A one-point row is a trainee row, and the offer leaves the promoted pair out: kimi trains on it.
  agent-queue add --project game --slug d-one --priority urgent --tags tier1 "Fix the menu footer #pts/1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item d-one on gotrain (kimi), a trainee run'
  assert_equal "$(qfield "$(qitem running d-one)" trainee)" gotrain:kimi
  # Tier 2, a row a ladder run took before, and a lane promotion (not a trainee one) are no direct rows.
  agent-queue add --project game --slug d-tier2 --priority low --tags tier2 "Fix the save layout #pts/3" >/dev/null
  HARNESSES=$DISPATCH_HARNESSES
  run direct_why "$(agent-queue show d-tier2 --json)" gotrain glm '{"direct":["gotrain:glm"]}'
  assert_failure; assert_output 'it is tier 2, and a direct run takes tier 1 only'
  run direct_why "$(agent-queue show d-two --json)" gotrain glm '{"direct":["gotrain:glm"]}'
  assert_failure; assert_output 'a ladder run took it once already (gotrain:glm)'
  run direct_why "$(agent-queue show d-tier2 --json)" gotrain glm '{"promoted":["gotrain:glm"],"direct":[]}'
  assert_failure; assert_output 'model-lane promoted gotrain:glm for no class of this item'
  # A harness whose source has no room (its direct run counted live there) takes no more.
  agent-queue add --project game --slug d-three --priority low --tags tier1 "Fix the save border #pts/3" >/dev/null
  run direct_why "$(agent-queue show d-three --json)" gotrain glm '{"direct":["gotrain:glm"]}'
  assert_success
  src_shut go 'go: its 2 live sessions are all it takes (max_live 2)'
  run direct_why "$(agent-queue show d-three --json)" gotrain glm '{"direct":["gotrain:glm"]}'
  assert_failure; assert_output 'gotrain: go: its 2 live sessions are all it takes (max_live 2)'
  run trainee_why "$(agent-queue show d-two --json)" gotrain
  assert_failure; assert_output 'a ladder run took it once already (gotrain:glm)'
}

@test "run: a machine that does not hold the fleet lease stands down and writes nothing" {
  game_ready
  worker '2.0 16 1 50'
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_OUT=$OTHER_HOLDS run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output "fleet-dispatch: run: ${OTHER_HOLDS#fleet-lease: }"
  assert_not_called 'wt new'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null)" ] || fail "a stood-down pass queued an item"
  [ ! -e "$FLEET_DISPATCH_DIR/headroom.json" ] || fail "a stood-down pass wrote the headroom"
  [ ! -e "$HOME/.local/state/agentctl/dispatch/candidates.jsonl" ] || fail "a stood-down pass wrote the candidates"
  [ -z "$(outcome)" ] || fail "a stood-down pass published an outcome: $(outcome)"
  FLEET_LEASE_STUB_RC=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  refute_output --partial 'would queue: game'
  # The negative control: on the holder the same pass runs and writes its headroom and outcome.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'would queue: game'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -s "$FLEET_DISPATCH_DIR/headroom.json" ] || fail "the holder's pass wrote no headroom"
  [ -n "$(outcome)" ] || fail "the holder's pass published no outcome"
}

@test "reap, start, fill and promote do nothing on a machine that does not hold the fleet lease" {
  game_ready
  worker '2.0 16 1 50'
  agent-queue add --project game --slug x "x" >/dev/null
  local verb
  for verb in reap start fill promote; do
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_OUT=$OTHER_HOLDS run "$REPO_ROOT/.local/bin/fleet-dispatch" "$verb" --item x
    assert_failure 1
    assert_output "fleet-dispatch: $verb: ${OTHER_HOLDS#fleet-lease: }"
  done
  assert_not_called 'wt new'
  [ -n "$(qitem queued x)" ] || fail "a stood-down verb moved the item"
  # The negative control: on the holder the guard lets the verb through.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  refute_output --partial 'holds the fleet lease'
}

@test "a lease no remote can say is a fault: run exits 1 and writes nothing; hosts prints the lease status" {
  game_ready
  worker '2.0 16 1 50'
  FLEET_LEASE_STUB_RC=2 FLEET_LEASE_STUB_OUT='fleet-lease: no remote of the store answered, so state cannot tell who holds the fleet lease and skips fleet-dispatch' \
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure 1
  assert_output --partial 'run: no remote of the store answered'
  [ ! -e "$FLEET_DISPATCH_DIR/headroom.json" ] || fail "a stood-down pass wrote the headroom"
  assert_not_called 'wt new'
  FLEET_LEASE_STUB_OUT='this machine (state) holds the fleet lease' run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  assert_line --index 0 'this machine (state) holds the fleet lease'
  assert_output --partial 'razer-laptop'
  FLEET_LEASE_STUB_OUT='this machine (state) holds the fleet lease' run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  refute_output --partial 'fleet lease'
}

@test "a worker not placed, one with no memory room or no mem verb, or one without wt, a peer store, a notes clone, or a store free of a merge conflict takes nothing" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  worker '2.0 16 1 50' false
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  assert_not_called 'ssh'
  worker '2.0 16 0 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop has no wt, or a store that is not a peer clone (store-sync join)'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  worker '2.0 16 1 50 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop: its store is in a merge conflict with origin'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  worker '2.0 16 1 50 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  refute_output --partial 'merge conflict'
  worker '2.0 16 1 50 0 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop has no ~/.notes clone'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  worker '2.0 16 1 50 0 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  refute_output --partial 'no ~/.notes clone'
  WORKER_MEM=$(mem_slots 0) worker '2.0 16 1 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop has room for 0 more sessions (2.5 GiB available less the 20% floor (2.0): 0.5 GiB, 0 sessions of 1024 MiB)'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  WORKER_MEM='' worker '2.0 16 1 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop did not report its memory (fleet-dispatch mem there'
}

# ar-8162: about 29 hand starts OOM-rebooted razer-laptop 2026-12-05; only a pass asked host_why.
@test "a hand start --host on a worker whose memory has no room, or one with young sessions filling it, is refused with host_why's reason (ar-8162)" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  export DISPATCH_HOST_MEM_MIN_PCT=20
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  # Half a session of room above the floor.
  WORKER_MEM=$(mem_slots 0) worker '2.0 16 1 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  assert_failure
  assert_output --partial 'start: razer-laptop has room for 0 more sessions ('
  assert_output --partial '; fix-menu stays queued'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the refused hand start moved the item: $output"
  # Room for two by MemAvailable, but two sessions started a minute ago hold 100 MB each of the 1 GiB they will use.
  WORKER_MEM="$(mem_slots 2)"$'\ns 102400 60\ns 102400 60' worker '2.0 16 1 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  assert_failure
  assert_output --partial 'charged to 2 young sessions'
  assert_not_called 'wt new'
  # NEGATIVE CONTROL: room for one, the same hand start opens there.
  WORKER_MEM=$(mem_slots 1) worker '2.0 16 1 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
}

# ar-8162 review: two parallel hand starts both read the worker's count before either recorded its session.
@test "a hand start --host waits on the worker's start lock and refuses when another hand start holds it (ar-8162)" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  worker '2.0 16 1 50'
  mkdir -p "$FLEET_DISPATCH_DIR/.start"
  exec 9>"$FLEET_DISPATCH_DIR/.start/host-razer-laptop.lock"
  flock -n 9
  DISPATCH_START_WAIT=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  exec 9>&-
  assert_failure
  assert_output --partial 'start: another hand start on razer-laptop held its lock for 1s; fix-menu stays queued'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the refused hand start moved the item: $output"
}

# ar-2891: on 2026-11-24 razer-laptop sat at 1 live item while 92 heavy or plan items could only run here.
@test "a heavy item goes to a worker that clones its repo and holds 2 of its units; with 1 free the worker refuses it" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_PER_PASS=2
  WORKER_MEM=$(mem_slots 1) worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug bake --priority high --weight heavy "Bake the lights" >/dev/null
  # Negative control: the worker's memory holds one session, so the heavy item has no place.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'machine pace: bake'
  assert_output --partial 'no fleet worker takes it'
  assert_not_called 'wt new'
  # With room for two it goes there, and takes both: the light item behind it finds the worker full.
  WORKER_MEM=$(mem_slots 2) worker '2.0 16 1 50'
  agent-queue add --project game --slug fix-menu --priority low "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item bake on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
  [ -n "$(qitem queued fix-menu)" ] || fail "a light item started on a worker the heavy start filled: $output"
}

@test "a plan item goes to a worker, which reads the plan from its store peer clone" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug phase --priority high "Phase 2 of the plan" >/dev/null
  printf '# p\n\n## Phases\n\n- [ ] Phase 2\n' > "$SANDBOX/p.md"
  sed -i "s|^mode: oneshot\$|&\\nplan: $SANDBOX/p.md|" "$(qitem queued phase)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item phase on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
}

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

# ar-4971: the hub bar's Machines line reads each worker's slots from the pass's snapshot, never over ssh itself.
@test "a real pass stores hosts --json as one array beside the candidates; a dry pass writes none; it runs no ssh for stuck" {
  route_ready
  acct main:ok
  WORKER_MEM=$(mem_slots 1) worker '2.0 16 1 50'
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  [ ! -e "$snap" ] || fail "a dry pass wrote the hosts snapshot"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  assert_equal "$(jq -c '[.[] | select(.holder | not) | {name, max_live}]' "$snap")" '[{"name":"razer-laptop","max_live":1}]'
  jq -e '.[0].free | type == "number"' "$snap" >/dev/null || fail "the worker's free slots are not a number: $(cat "$snap")"
  # The same rows `hosts --json` prints, so a reader of the file and of the verb agree.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -c '[.name, .max_live]' <<<"$output")" "$(jq -c '.[0] | [.name, .max_live]' "$snap")"
  # stuck_on is one ssh per worker and the bar reads no stuck, so the snapshot leaves it null.
  jq -e '.[0].stuck == null' "$snap" >/dev/null || fail "the snapshot counted stuck items: $(cat "$snap")"
  [ -z "$(ls "${snap%/*}" | grep '^hosts\.json\.')" ] || fail "a temp file was left behind: $(ls "${snap%/*}")"
}

# ar-7915: a pass wrote hosts.json only at its end, so a cleared store conflict stayed on the bar for a 23-minute pass.
@test "a kick that probed the workers rewrites the hosts snapshot, each row with a numeric probed epoch; a kick beside a pass leaves it" {
  route_ready
  acct main:ok
  # The probe's ninth field is the worker's clock when it answered (`date +%s` after btime).
  worker '2.0 16 1 50 0 1 - 1764640000 1764650000'
  fleet_state 0
  export FLEET_HOST=state
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  # A pass first, for the headroom and failure rates the kick's rows reuse; then a snapshot no probe wrote.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  echo '[]' > "$snap"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_equal "$(jq -c '[.[] | .name]' "$snap")" '["razer-laptop","state"]'
  assert_equal "$(jq -c '.[0].probed' "$snap")" 1764650000
  jq -e 'all(.[]; .probed | type == "number")' "$snap" >/dev/null || fail "a row has no numeric probed: $(cat "$snap")"
  # The kick read no queue for the rates: they are the last snapshot's, here the [] it replaced.
  assert_equal "$(jq -c 'map(.fails)' "$snap")" '[null,null]'
  # Negative control: a kick beside a pass outside its start phase (the mark names the kick itself, exec'd under the
  # held lock) probes and may start, but leaves the snapshot to the pass's own write.
  mkdir -p "$FLEET_DISPATCH_DIR"
  echo '[]' > "$snap"
  run flock "$FLEET_DISPATCH_DIR/.lock" bash -c 'echo $$ > "$1/.beside-open"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  refute_output --partial 'a pass is in its start phase'
  assert_equal "$(cat "$snap")" '[]'
}

# ar-7337: the bar's line under each worker (firing alerts, 7-day failure rate, last boot, why) reads this snapshot, never ssh.
# done_on <slug> <host> <outcome> [finished] -- a finished item that ran on <host>, in the queue's done/ for today.
done_on() {
  local d="$AGENT_QUEUE_DIR/done/$(date -u +%F)"
  mkdir -p "$d"
  printf 'slug: %s\nproject: game\ntitle: t\nhost: %s\nstatus: ok\noutcome: %s\nfinished: %s\n' \
    "$1" "$2" "$3" "${4:-$(date -u +%FT%TZ)}" > "$d/20261202-000000-$1.md"
}

@test "the hosts snapshot carries each worker's boot, firing alerts and 7-day failure rate; an OK watch or an older probe says none" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50 0 1 - 1764640000'
  # Two failed and one landed on the worker, a cancelled one and a workstation one (no host) are left out of the rate.
  done_on f1 razer-laptop failed; done_on f2 razer-laptop failed; done_on l1 razer-laptop landed
  done_on c1 razer-laptop cancelled; done_on w1 '' failed
  # An item that finished before the window is no part of it.
  done_on old razer-laptop failed "$(date -u -d '9 days ago' +%FT%TZ)"
  local w="$HOME/.local/state/watch-companion"
  mkdir -p "$w"
  printf 'TRIP\n' > "$w/alertmanager-fleet.state"
  printf 'HostDownUnexplained razer-laptop\nNodeQuarantined asus-laptop\n' > "$w/alertmanager-fleet.out"
  export TRIAGE_WATCH_STATE="$w"
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  assert_equal "$(jq -c '.[0] | [.boot, .alerts, .fails]' "$snap")" '[1764640000,["HostDownUnexplained"],{"failed":2,"total":3}]'
  # Negative control: an alertmanager-fleet watch that reads OK has no firing alert, whatever its last evidence holds.
  printf 'OK\n' > "$w/alertmanager-fleet.state"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(jq -c '.[0].alerts' "$snap")" '[]'
  # A probe from a worker's older fleet-dispatch (no boot field) reads null, not a wrong number.
  worker '2.0 16 1 50 0 1 -'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(jq -c '.[0].boot' "$snap")" null
}

# ar-7611: the lease holder is in the roster but no worker, so its bar line read live 24 with no cap, free slots or note.
@test "the hosts snapshot carries the lease holder's own row: its pace target, free run units, held reason, boot and rate since its tenure" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50'
  export FLEET_HOST=state
  # The tenure began two days ago: a hostless (holder's own) session started before it ran under the last holder.
  mkdir -p "$HOME/.agent/.sync"
  local ten; ten=$(date -u -d '2 days ago' +%s)
  echo "$ten" > "$HOME/.agent/.sync/since-fleet"
  local s d="$AGENT_QUEUE_DIR/done/$(date -u +%F)"
  # h3 names the holder as its host (settle reads that as none) and starts with fractional seconds: both count.
  done_on h1 '' failed; done_on h2 '' landed; done_on h3 state failed; done_on h0 '' failed; done_on w1 razer-laptop failed
  for s in h1 h2; do printf 'started: %s\n' "$(date -u -d '1 day ago' +%FT%TZ)" >> "$d/20261202-000000-$s.md"; done
  printf 'started: %s\n' "$(date -u -d "@$ten" +%FT%T).250Z" >> "$d/20261202-000000-h3.md"
  printf 'started: %s\n' "$(date -u -d '3 days ago' +%FT%TZ)" >> "$d/20261202-000000-h0.md"
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  local hr="$FLEET_DISPATCH_DIR/headroom.json"
  assert_equal "$(jq -c '[.[] | .name]' "$snap")" '["razer-laptop","state"]'
  assert_equal "$(jq -c '.[1] | [.holder, .max_live, .free, .why]' "$snap")" "$(jq -c '[true, .max_live, ([.slots_free, 0] | max), (.held // "")]' "$hr")"
  jq -e '.[1].boot | type == "number"' "$snap" >/dev/null || fail "the holder's boot is not a number: $(cat "$snap")"
  assert_equal "$(jq -c '.[1].fails' "$snap")" "{\"failed\":2,\"total\":3,\"since\":$ten}"
  assert_equal "$(jq -c '.[0].fails' "$snap")" '{"failed":1,"total":1}'
  # No tenure on record: the holder's rate is null, never the whole window guessed as its own.
  rm "$HOME/.agent/.sync/since-fleet"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(jq -c '.[1].fails' "$snap")" null
}

# ar-7914: while machine_why holds local starts and a worker is open, machine_here_why drops it while
# remote_open, so headroom held is empty; the holder's row must still name that hold instead of showing none.
@test "the lease holder's row names its machine hold when headroom held none and machine_why holds local starts" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50'
  headroom_last() { echo '{"max_live": 50, "slots_free": 34}'; }
  machine_why() { echo "load 28.28 on 28 cores is over the 0.99 pace"; }
  remote_open() { return 0; }
  local row; row=$(holder_row '{}')
  assert_equal "$(jq -r .why <<<"$row")" "starts here held: load 28.28 on 28 cores is over the 0.99 pace; workers take them"
  assert_equal "$(jq -r .holder <<<"$row")" true
  # With no worker open the row names the hold and never says workers take the starts.
  remote_open() { return 1; }
  assert_equal "$(holder_row '{}' | jq -r .why)" 'starts here held: load 28.28 on 28 cores is over the 0.99 pace'
  # Negative control: with machine_why empty the why is as before, empty; a gate that held the pass wins over machine_why.
  machine_why() { :; }
  assert_equal "$(holder_row '{}' | jq -r .why)" ''
  headroom_last() { echo '{"max_live": 50, "slots_free": 0, "held": "slots full"}'; }
  machine_why() { echo "load 28.28 on 28 cores is over the 0.99 pace"; }
  assert_equal "$(holder_row '{}' | jq -r .why)" 'slots full'
}

# ar-8387: razer-laptop read 8 running of 6 with an empty why: a worker was open, so the pass's gate held nothing, and
# the machine hold was empty too. The row names this machine's memory room (units_max below the pace target) once no run unit is free.
@test "the lease holder's row names its memory room when its run units are full and nothing else held the pass" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50'
  machine_why() { :; }
  remote_open() { return 0; }
  headroom_last() { echo '{"max_live": 50, "units_max": 6, "live_runs": 8, "slots_free": 0, "workers_free": 3, "room_why": "6.0 GiB of room, 6 sessions of 1024 MiB"}'; }
  local row; row=$(holder_row '{}')
  assert_equal "$(jq -r .why <<<"$row")" 'memory room full: 8 run units of 6 (this machine'\''s memory: 6.0 GiB of room, 6 sessions of 1024 MiB); workers take them'
  assert_equal "$(jq -c '[.max_live, .free]' <<<"$row")" '[6,0]'
  # Freed sessions (waiting on the human) fill the room while the live runs leave some: the count says so; an unread room_why is left out.
  headroom_last() { echo '{"max_live": 50, "units_max": 6, "live_runs": 4, "slots_free": 0}'; }
  assert_equal "$(holder_row '{}' | jq -r .why)" 'memory room full: 4 run units and the sessions waiting on the human of 6; workers take them'
  # Room for the pace target (units_max is the pace target) and no worker open: the same fullness is named without the memory or the workers.
  remote_open() { return 1; }
  headroom_last() { echo '{"max_live": 6, "units_max": 6, "live_runs": 6, "slots_free": 0}'; }
  assert_equal "$(holder_row '{}' | jq -r .why)" 'run units full: 6 run units of 6'
  # Negative controls: a free run unit leaves why empty, and a gate that held the pass wins.
  headroom_last() { echo '{"max_live": 50, "units_max": 6, "live_runs": 4, "slots_free": 2}'; }
  assert_equal "$(holder_row '{}' | jq -r .why)" ''
  headroom_last() { echo '{"max_live": 50, "units_max": 6, "live_runs": 8, "slots_free": 0, "held": "pace target: 50 live sessions, the pace target is 50"}'; }
  assert_equal "$(holder_row '{}' | jq -r .why)" 'pace target: 50 live sessions, the pace target is 50'
}

# ar-7271: 2026-12-01 09:58-17:33 this machine's store sat in a merge conflict while passes placed on razer-laptop,
# whose clone never held those items: 24 read running with no session and 6 slugs got a second active file.
@test "a worker takes no start while this machine's store has not reached origin, by a pass or by hand; the item stays queued" {
  # The line names the dispatcher's store, not the worker's (ar-7832).
  export FLEET_HOST=disp
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub store-sync-age 'echo "store sync stuck: a merge conflict with origin has stopped every sync since 2026-12-01 09:58"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial "razer-laptop: the dispatcher disp's store has not reached origin (store sync stuck: a merge conflict with origin"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "an item started on a worker while this store was split: $output"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  assert_failure
  assert_output --partial "start: razer-laptop: the dispatcher disp's store has not reached origin"
  assert_output --partial 'fix-menu stays queued'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the refused hand start moved the item: $output"
  # Negative control: once the store is current, the same pass places it there.
  stub store-sync-age 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  refute_output --partial "has not reached origin"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-menu on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
}

# ar-4554: 2026-12-03 razer-laptop held the lease with no unity-core clone; the workstation took the item,
# and every start failed on the lease holder's missing checkout for 10h.
@test "a placed start cuts its worktree on the worker when this machine has no clone of the repo" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  rm -rf "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'no repo to cut a worktree from'
  assert_output --partial 'started queue item fix-menu on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu $LAUNCH_ENV"
  # Negative control: a local start still needs the checkout here.
  agent-queue add --project game --slug fix-hud --priority high "Fix the hud" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-hud
  assert_failure
  assert_output --partial 'start: no repo to cut a worktree from for game (--cwd)'
}

# ar-7614: on 2026-12-03 and 12-04 no worker took a unity-core item, so each pass started it on the lease holder
# (razer-laptop, no unity-core clone), and 60 starts FAILED there.
@test "an item no worker takes waits when this machine has no checkout of its repo" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  echo "$SANDBOX/repos/game" > "$NOTES_FIXTURE/ssh.missing"
  rm -rf "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'no repo to cut a worktree from'
  assert_output --partial "this machine has no checkout of $SANDBOX/repos/game, and no fleet worker with one takes it now"
  # A hold by design, like a full share: NOOP, never the BLOCKED fleet-liveness reads as a stall.
  assert_output --partial 'no checkout here for game: '
  assert_equal "$(outcome)" NOOP
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the item left the queue: $output"
  # Negative control: with the checkout here, the same pass starts it here.
  mkdir -p "$SANDBOX/repos/game"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-menu'
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game :: "
}

# ar-8338: other-bugs-literaly-worst-fuzzy-p1..p3 started on razer-laptop 2026-12-06 while the plan they name was in
# the workstation's store only; their sessions had no plan to read.
@test "a start --host pulls the item's plan onto the worker before its pane opens, and refuses when it is still missing there (ar-8338)" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50'
  local plan="$HOME/.agent/plans/_live/fix-plan.md" wh="$SANDBOX/razer-home"
  mkdir -p "${plan%/*}" "$wh"
  printf '# plan\n\n## Phases\n\n- [ ] P1 fix\n' > "$plan"
  export ORIG_HOME="$HOME" WORKER_HOME="$wh"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  sed -i "/^mode:/a plan: $plan" "$(qitem queued fix-menu)"
  # The worker's pull brings the plan only when PULL_PLAN is set, as a store sync of its clone does once origin holds it.
  stub systemd-run 'echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"
[ -z "${PULL_PLAN:-}" ] || { mkdir -p "$(dirname "$HOME/$PULL_PLAN")"; cp "$ORIG_HOME/$PULL_PLAN" "$HOME/$PULL_PLAN"; }'
  # Absent on the worker, and its pull does not bring it: the start is refused, the item stays queued, no pane opens.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  assert_failure
  assert_output --partial 'start: razer-laptop does not hold the plan .agent/plans/_live/fix-plan.md after its store sync'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the refused start moved the item: $output"
  [ ! -e "$wh/.agent/plans/_live/fix-plan.md" ] || fail "the plan reached the worker with no pull"
  # Its pull brings the plan: it is on the worker before wt new, which opens the pane.
  PULL_PLAN=.agent/plans/_live/fix-plan.md run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  assert_success
  [ -f "$wh/.agent/plans/_live/fix-plan.md" ] || fail "the plan is not on the worker: $output"
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
  local pull wtnew
  pull=$(grep -n '^systemd-run --user --wait --quiet --collect store-sync$' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  wtnew=$(grep -n '^wt new --host razer-laptop' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  [ -n "$pull" ] && [ -n "$wtnew" ] && [ "$pull" -lt "$wtnew" ] || fail "the worker's pull did not run before wt new (pull=$pull wt=$wtnew)"
  # NEGATIVE CONTROL: a plan the worker already holds costs no pull.
  : > "$NOTES_FIXTURE/calls.log"
  agent-queue add --project game --slug fix-hud --priority high "Fix the hud" >/dev/null
  sed -i "/^mode:/a plan: $plan" "$(qitem queued fix-hud)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-hud --host razer-laptop
  assert_success
  wtnew=$(grep -n '^wt new --host razer-laptop' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  [ -n "$wtnew" ] && [ "$(head -n "$wtnew" "$NOTES_FIXTURE/calls.log" | grep -c '^systemd-run ')" = 0 ] || fail "a plan on the worker still pulled before the pane: $(cat "$NOTES_FIXTURE/calls.log")"
  # A plan outside the store's plans is no store file: the start does not wait on a sync that never carries it.
  printf '# plan\n' > "$HOME/loose-plan.md"
  agent-queue add --project game --slug fix-bar --priority high "Fix the bar" >/dev/null
  sed -i "/^mode:/a plan: $HOME/loose-plan.md" "$(qitem queued fix-bar)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-bar --host razer-laptop
  assert_success
}
