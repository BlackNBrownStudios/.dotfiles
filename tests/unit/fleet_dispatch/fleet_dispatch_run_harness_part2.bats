#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so CI shards can spread them (ar-5740).
# The setup and fixtures all use are in fleet_dispatch_run_harness.bash beside it.
# shard-seconds: 185 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'
load 'fleet_dispatch_run_harness_part2'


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


@test "held: a trainee pair model-lane holds from a class gets no row of it, and still trains on another class (ar-9068)" {
  trainee_ready
  export LANE=opus
  # Negative control: unheld, h-two's slug picks glm and it trains there.
  agent-queue add --project game --slug h-two --priority urgent --tags tier1 "Fix the menu border #pts/1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item h-two on gotrain (glm), a trainee run'
  # Held from the menu class: the same pick (h-four's slug lands on glm too) falls to the pair's other model.
  export LANE_HELD=gotrain:glm LANE_HELD_WHEN=menu
  agent-queue add --project game --slug h-four --priority urgent --tags tier1 "Fix the menu footer #pts/1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item h-four on gotrain (kimi), a trainee run'
  assert_equal "$(qfield "$(qitem running h-four)" trainee)" gotrain:kimi
  # Another class (a headline the hold does not name): the held pair takes the row, on glm as its pick says.
  agent-queue add --project game --slug h-five --priority urgent --tags tier1 "Fix the save border #pts/1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item h-five on gotrain (glm), a trainee run'
  assert_equal "$(qfield "$(qitem running h-five)" trainee)" gotrain:glm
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


@test "start, fill and promote do nothing on a machine that does not hold the fleet lease (reap runs on the holder: starved_stats)" {
  game_ready
  worker '2.0 16 1 50'
  agent-queue add --project game --slug x "x" >/dev/null
  local verb
  for verb in start fill promote; do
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


# The real fleet-lease, on a store of its own. 2026-12-21: razer-laptop's renewer wrote origin at 20:03 and its unit's timeout killed it while it
# wrote backup, before it saved what origin took, so a hand start there read the 20:00 record and refused (ar-11143).
@test "start: with backup's lease lapsed and origin's live, after a renewer killed writing backup, a hand start runs" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug by-hand --priority high "Fix the crash on load" >/dev/null
  local r="$SANDBOX/lease-remotes" t0=1800000000
  git init -q --bare -b master "$r/origin.git"
  git init -q --bare -b master "$r/backup.git"
  mkdir -p "$SANDBOX/lease-store/.sync"
  echo joined > "$SANDBOX/lease-store/.sync/peer"
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$r/origin.git" "$r/backup.git" > "$SANDBOX/lease.env"
  stub fleet-lease "AGENT_STORE_DIR='$SANDBOX/lease-store' STORE_SYNC_CONF='$SANDBOX/lease.env' STORE_SYNC_SSH_KEY=/nonexistent exec '$REPO_ROOT/.local/bin/fleet-lease' \"\$@\""
  export FLEET_LEASE_NOW=$t0
  fleet-lease fleet-dispatch 2>/dev/null
  export FLEET_LEASE_NOW=$((t0 + 301))
  printf '#!/bin/sh\nkill -TERM "$(cat "%s")"\nexit 1\n' "$SANDBOX/renewer.pid" > "$r/backup.git/hooks/pre-receive"
  chmod +x "$r/backup.git/hooks/pre-receive"
  run -143 bash -c 'echo $$ > "$1"; exec fleet-lease renew' _ "$SANDBOX/renewer.pid"
  assert_equal "$(git -C "$r/origin.git" show lease/fleet:lease | sed -n 's/^expires=//p')" "$((t0 + 601))"
  assert_equal "$(git -C "$r/backup.git" show lease/fleet:lease | sed -n 's/^expires=//p')" "$((t0 + 300))"

  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item by-hand
  assert_success
  assert_output --partial 'started game-agent-1: game: by-hand'
  [ -n "$(qitem running by-hand)" ] || fail "the hand start left the item queued: $output"
}


@test "a worker not placed, one with no memory room or no mem verb, or one without wt, a peer store, a notes clone, or a store free of a merge conflict takes nothing" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  worker '2.0 16 1 50' false
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  # No probe and no start: the one call an unplaced peer gets is the pass's headroom push (headroom.rs write_op, ar-8965).
  local push="'fleet-put' 'agentctl/dispatch/headroom.json'"
  assert_called "$push"
  assert_equal "$(grep -c '^ssh ' "$NOTES_FIXTURE/calls.log")" "$(grep -cF -- "$push" "$NOTES_FIXTURE/calls.log")"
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


# ar-8968: hp-victus answered the pass's probe, a later call ran past 90s, and every item after it was placed there and failed.
@test "a worker whose ssh call ran past the deadline earlier in the run takes no more starts, though its probe answered (ar-8968)" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  worker '2.0 16 1 50'
  # NEGATIVE CONTROL: the probe answers and nothing marks the worker, so it takes the start.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  refute_output --partial 'earlier in this run'
  # The probe answers, then the run's marker for the worker's dest appears (_fh_ssh, a call past the deadline).
  echo 'kb@192.0.2.26' > "$NOTES_FIXTURE/ssh.wedge"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop did not answer over ssh earlier in this run'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the pass moved the item: $output"
}


# ar-8162: about 29 hand starts OOM-rebooted razer-laptop 2026-12-05; only a pass asked the host verdict.
@test "a hand start --host on a worker whose memory has no room, or one with young sessions filling it, is refused with the host's reason (ar-8162)" {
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
  start_locks_now
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  exec 9>&-
  assert_failure
  assert_output --partial 'start: another hand start on razer-laptop held its lock for 120s; fix-menu stays queued'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the refused hand start moved the item: $output"
}


# ar-2891: on 2026-11-24 razer-laptop sat at 1 live item while 92 heavy or plan items could only run here.
@test "a heavy item goes to a worker that clones its repo and holds 2 of its units; with 1 free the worker refuses it" {
  project game beta "$SANDBOX/repos/game"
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
