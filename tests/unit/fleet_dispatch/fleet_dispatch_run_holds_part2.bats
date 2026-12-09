#!/usr/bin/env bats
# The second half of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740).
# The setup and fixtures both use are in fleet_dispatch_run_holds.bash beside it.
# shard-seconds: 1220 (measured, PR run 47766012778, 981 in main's table before the 2026-12-07 reseed; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

# 2026-11-19: red ar-3613 (vaultwarden-backup-fresh) went to razer-laptop, which has no NAS mount,
# no home-k3s kubeconfig and none of the watch state, so the session could not run its probe.
@test "a red queue item is never placed on a fleet worker: its probe and evidence are this machine's" {
  red_held_machine
  worker '2.0 16 1 50'
  agent-queue add --project game --slug red-vault --priority urgent --tags 'red watch cause:ab12' "check(watch): vault tripped" >/dev/null
  # Held here with no red floor, the red waits for this machine with a worker open.
  DISPATCH_RED_FLOOR=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'red-vault (fleet-assess says HOLD'
  assert_output --partial 'and no fleet worker takes it)'
  assert_not_called 'wt new'
  # The red floor open, the red starts here, past the hold, and still not on the worker.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item red-vault on the red floor'
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=red-vault"
  assert_not_called 'wt new --host'
}

@test "a worker start whose store sync fails on the worker says the worker store may not hold it" {
  game_ready
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  echo 1 > "$NOTES_FIXTURE/systemd-run.rc"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'start: razer-laptop could not run its store sync, so its store may not hold fix-menu as running'
  assert_not_called "exec env 'agent-queue' 'show' 'fix-menu'"
  [ -n "$(qitem running fix-menu)" ] || fail "fix-menu is not running"
}

# ar-8363: a full store-sync holds store-sync's one lock, so a push inside each launch ran a round's worker starts one
# after another (11 starts of one round recorded over 82 s on 2026-12-08).
@test "a round's worker starts share one store push before their panes and one after, never one a launch (ar-8363)" {
  game_ready
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue add --project game --slug fix-sound --priority high "Fix the sound" >/dev/null
  DISPATCH_PER_PASS=2 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-sound"
  assert_output --regexp 'start: store push for (fix-menu fix-sound|fix-sound fix-menu) before their panes: [0-9]+s'
  assert_output --regexp 'start: store push for (fix-menu fix-sound|fix-sound fix-menu) after their starts: [0-9]+s'
  assert_output --regexp 'start: store pull on razer-laptop for (fix-menu fix-sound|fix-sound fix-menu): [0-9]+s'
  local log="$NOTES_FIXTURE/calls.log" link wtnew pull
  link=$(grep -n "exec env 'claude-acct' 'link'" "$log" | head -1 | cut -d: -f1)
  wtnew=$(grep -n '^wt new --host razer-laptop' "$log" | tail -1 | cut -d: -f1)
  pull=$(grep -n '^systemd-run --user --wait --quiet --collect store-sync$' "$log" | head -1 | cut -d: -f1)
  [ -n "$link" ] && [ -n "$wtnew" ] && [ -n "$pull" ] || fail "no launch or pull in the calls (link=$link wt=$wtnew pull=$pull)"
  # No full sync inside either launch, one before them, and one between the launches and the worker's one pull.
  assert_equal "$(awk -v l="$link" -v w="$wtnew" 'NR > l && NR < w && /^store-sync *$/' "$log" | wc -l)" 0
  assert_equal "$(awk -v l="$link" 'NR < l && /^store-sync *$/' "$log" | wc -l)" 1   # the round's push: this pass fills after its starts
  assert_equal "$(awk -v w="$wtnew" -v p="$pull" 'NR > w && NR < p && /^store-sync *$/' "$log" | wc -l)" 1
  assert_equal "$(grep -c '^systemd-run --user --wait --quiet --collect store-sync$' "$log")" 1
  [ -n "$(qitem running fix-menu)" ] && [ -n "$(qitem running fix-sound)" ] || fail "both items are not running"
}

# 2026-11-18: a 96 C workstation (fleet-assess HOLD) held every start for hours while razer-laptop sat
# at load 1.3 with 3 free slots. fleet-assess reads only this machine, so it holds only a start here.
@test "a fleet-assess HOLD here places a light item on an open worker; with no worker open it holds the pass" {
  game_ready
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  # Negative control: the worker is under its memory floor, so nothing takes the item and the HOLD stands.
  WORKER_MEM='mem 67108864 8053063 - - - 0' worker '2.0 16 1 12'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fleet-assess says HOLD'
  assert_not_called 'wt new'
  worker '2.0 16 1 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  # Nothing started on this machine while it holds.
  ! grep '^wt new ' "$NOTES_FIXTURE/calls.log" | grep -qv -- '--host ' || fail "a start ran on this machine under a fleet-assess HOLD"
}

@test "negative control: under a fleet-assess HOLD here with a worker open, a heavy item no worker takes starts nowhere" {
  project game beta "$SANDBOX/repos/game"   # no board row: the heavy item is the only work
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  # Room for one light session, so the heavy item (2) does not fit there.
  WORKER_MEM='mem 67108864 14994637 - - - 0' worker '2.0 16 1 50'
  agent-queue add --project game --slug bake-lights --priority high "Bake the lights" >/dev/null
  sed -i '/^mode:/a weight: heavy' "$AGENT_QUEUE_DIR"/queued/*-bake-lights.md
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fleet-assess says HOLD, and no fleet worker takes it'
  assert_not_called 'wt new'
}

# 2026-11-18: razer-laptop's load per core read 0.27 while 52 freqtrade pods held 10.7 GB of its 32,
# so load alone would have placed sessions on it until it ran out of memory.
@test "a worker under the memory floor, or one that reports no memory, takes nothing; one over it takes the item" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  WORKER_MEM='mem 67108864 8053063 - - - 0' worker '2.0 16 1 12'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop has room for 0 more sessions ('
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new --host'
  WORKER_MEM='' worker '2.0 16 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop did not report its memory (fleet-dispatch mem there'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new --host'
  # The floor is the knob: the same worker, 1.5 GiB over a 12% floor, takes the item at that floor.
  WORKER_MEM='mem 67108864 9625927 - - - 0' worker '2.0 16 1 14'
  DISPATCH_HOST_MEM_MIN_PCT=12 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

# 2026-11-25: tuf-b550 read 101-105 C at under 1x cores and powered off at 110 C, so heat holds a worker at any load.
@test "a worker whose CPU reads at or over the critical mark takes nothing, and the skip names its temperature" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  worker '2.0 16 1 50 0 1 101.5'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop: CPU at 101.5 C is at or over the 100 C critical mark'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new --host'
  # At the mark exactly it still holds; the mark is cpu-temp.sh's knob.
  worker '2.0 16 1 50 0 1 100.0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop: CPU at 100.0 C is at or over the 100 C critical mark'
  # Negative control: under the mark, no sensor (-) and an older probe with no field all take the item.
  for p in '2.0 16 1 50 0 1 99.9' '2.0 16 1 50 0 1 -' '2.0 16 1 50 0 1'; do
    worker "$p"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
    refute_output --partial 'critical mark'
  done
  worker '2.0 16 1 50 0 1 96'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

# 2026-11-18: canary work filled the workstation first while razer-laptop sat idle.
@test "fleet_first: a canary item goes to a worker that lists canary while this machine has room" {
  project game beta "$SANDBOX/repos/game"   # no board row: the canary is the only item
  worker '2.0 16 1 50' true '[canary]'
  agent-queue add --project game --slug c --from canary --tags canary "Canary eval c: run fleet-bench canary start c" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=c"
}

@test "fleet_first: a canary starts here when the worker that lists canary does not take a session" {
  project game beta "$SANDBOX/repos/game"   # no board row: the canary is the only item
  WORKER_MEM='mem 67108864 8053063 - - - 0' worker '2.0 16 1 12' true '[canary]'   # under its memory floor
  agent-queue add --project game --slug c --from canary --tags canary "Canary eval c: run fleet-bench canary start c" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item c'
  assert_not_called 'wt new --host'
}

@test "fleet_first: a canary goes to a worker that does not list its class too, since workers fill first (ar-7338)" {
  project game beta "$SANDBOX/repos/game"   # no board row: the canary is the only item
  worker '2.0 16 1 50' true '[other-only]'
  agent-queue add --project game --slug c --from canary --tags canary "Canary eval c: run fleet-bench canary start c" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=c"
}

@test "fleet_first: a plain item goes to a worker that lists canary, since workers fill first (ar-7338)" {
  project game beta "$SANDBOX/repos/game"   # no board row: the queue item is the only one
  worker '2.0 16 1 50' true '[canary]'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

# 2026-12-03 to 12-05, razer-laptop holding the lease placed 211 of 580 starts on the workstation, its roomiest
# worker. The workstation goes last whatever host holds the lease (ar-7609); the test above is the negative control:
# a worker that is not the workstation still takes a plain item ahead of this machine.
@test "the workstation as a worker goes last: a plain item starts here while this machine has room (ar-7609)" {
  project game beta "$SANDBOX/repos/game"   # no board row: the queue item is the only one
  WORKER_LOCAL=1 worker '2.0 16 1 50'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  assert_not_called 'wt new --host'
}

@test "the workstation as a worker takes a plain item when this machine's pace holds it (ar-7609)" {
  project game beta "$SANDBOX/repos/game"
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  WORKER_LOCAL=1 worker '2.0 16 1 50'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

@test "an item this machine cannot run goes to the workstation ahead of here: no checkout here, or its cluster login, a red's too (ar-7609, ar-4554)" {
  project game beta "$SANDBOX/repos/game"
  WORKER_LOCAL=1 worker '2.0 16 1 50'
  export FLEET_LEASE_TOOLS_HOLDER=razer-laptop
  agent-queue add --project game --slug fix-cl --priority high --tags needs:cluster "Fix the cluster job" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-cl"
  # A red that needs the login goes there as well: a red stays here, but here it can never start (ar-7312 sat 10h, ar-4554).
  agent-queue add --project game --slug red-cl --priority high --tags 'red alert cause:ab12 needs:cluster' "check(alert): forge firing" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=red-cl"
  unset FLEET_LEASE_TOOLS_HOLDER
  rm -rf "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

@test "unpark of preempted sessions draws on the wake budget: 3 a settle window, the rest wait for a later pass" {
  mkdir -p "$PARKED_DIR"
  local i
  for i in 1 2 3 4 5; do
    printf '%s\n' "session=s$i" server=lab why=preempt "parked=$i" > "$PARKED_DIR/lab:s$i"
  done
  stub claude-acct 'echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"'
  preempt_items() { :; }
  live_units() { echo 0; }
  item_sessions() { :; }
  TARGET=10 DRY=0
  run unpark_preempted
  assert_success
  assert_equal "$(grep -c 'claude-acct unpark' "$NOTES_FIXTURE/calls.log")" 3
  assert_called 'claude-acct unpark lab:s3'
  assert_not_called 'claude-acct unpark lab:s4'
  assert_output --partial 'unpark lab:s4 waits for the wake budget'
}

@test "project share: at or over its cap a capped project's item waits and another project's starts; an empty table is off" {
  two_items
  share_history 1 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: game 1 of 2 items started in 24h, 50% against a 30% cap: full'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  assert_output --partial 'passed 1 item held by project share: game started 1 of the 2 items in 24h, at or over its 30% (DISPATCH_PROJECT_SHARE)'
  [ -n "$(qitem queued fix-game)" ] || fail "the held capped item stays queued"
  # The negative control: the same queue with the cap off starts the head of it.
  agent-queue move fix-game done --status cancelled >/dev/null; agent-queue move fix-app done --status cancelled >/dev/null
  agent-queue add --project game --slug fix-game-2 --priority high "fix the game" >/dev/null
  agent-queue add --project app --slug fix-app-2 --priority low "fix the app" >/dev/null
  DISPATCH_PROJECT_SHARE='' run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-game-2'
  refute_output --partial 'project share'
}

@test "project share: under the cap, or for an urgent or #requested item, a capped project's item starts" {
  two_items
  share_history 1 3
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started game-agent-1: game: fix-game'
  refute_output --partial 'project share'
  share_history 2 0   # 3 of 6 now
  for t in "--priority urgent" "--tags requested"; do
    agent-queue list --json --state active 2>/dev/null | jq -r 'select(.project == "game") | .slug' | while read -r s; do agent-queue move "$s" done --status cancelled >/dev/null; done
    # shellcheck disable=SC2086 # $t is two words on purpose
    agent-queue add --project game --slug "ask-$RANDOM" $t "the human's ask" >/dev/null
    : > "$NOTES_FIXTURE/calls.log"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_success
    assert_output --partial 'started game-agent-1: game: ask-'
    refute_output --partial 'held by project share'
  done
}

# ar-2550: in an open pass the human floor never runs, so the cap held the human's approved plan phases
# 7h while the let-go started low board rows, and queued age p90 went past its bound.
@test "project share: a ready phase of a plan the human approved passes the cap in an open pass" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  share_history 1 1
  printf '# pa\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/pa.md"
  agent-queue add --plan "$SANDBOX/pa.md" --project game --priority low >/dev/null
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: '
  [ -z "$(qitem queued pa-p1)" ] || fail "the approved plan phase waited at the project share cap"
  # The negative control: the high capped item with no plan, ahead of it in queue order, waits.
  [ -n "$(qitem queued fix-game)" ] || fail "a capped item with no plan passed the cap"
  # A plan a session queued (not `from: human`) waits at the cap like any capped item.
  agent-queue move fix-game done --status cancelled >/dev/null
  printf '# pb\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/pb.md"
  agent-queue add --plan "$SANDBOX/pb.md" --project game --priority high --from session >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  [ -n "$(qitem queued pb-p1)" ] || fail "a session's plan phase passed the project share cap"
}

# ar-4436: validate-ar-5194 waited 113m at the share cap (2026-11-24), the review of a PR whose chain
# the cap had already let start, and tripped chain-lag.
@test "project share: a high plan phase or validate item behind a closed after: passes the cap; a plain --after follow-up and a low phase wait" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  share_history 1 1
  export DISPATCH_PER_PASS=1
  # The chain's phase before closed ok; the queue files no phase behind an open one (it waits on its board row).
  agent-queue add --project game --slug pc-one --priority high --from session "pc phase one" >/dev/null
  agent-queue move pc-one running >/dev/null; agent-queue move pc-one done --status ok >/dev/null
  printf '# pc\n\n## Phases\n\n- [ ] two\n' > "$SANDBOX/pc.md"
  agent-queue add --plan "$SANDBOX/pc.md" --project game --priority high --from session --after pc-one >/dev/null
  # The negative control: a plain follow-up behind the same closed item, high by default and ahead in queue order, waits.
  agent-queue add --project game --slug follow-game --from session --after pc-one "a follow-up" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: pc-p1'
  [ -n "$(qitem queued follow-game)" ] || fail "a plain --after follow-up passed the project share cap"
  # A validate item passes the same way.
  agent-queue add --project game --slug validate-game --priority high --tags validate --from auto:validate --after pc-one "check(validate): pc-one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: validate-game'
  [ -n "$(qitem queued follow-game)" ] || fail "a plain --after follow-up passed the project share cap"
  # A low phase waits like any capped item: chain-lag bounds urgent and high only.
  agent-queue move follow-game done --status cancelled >/dev/null
  agent-queue add --project game --slug pd-one --priority low --from session "pd phase one" >/dev/null
  agent-queue move pd-one running >/dev/null; agent-queue move pd-one done --status ok >/dev/null
  printf '# pd\n\n## Phases\n\n- [ ] two\n' > "$SANDBOX/pd.md"
  agent-queue add --plan "$SANDBOX/pd.md" --project game --priority low --from session --after pd-one >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  [ -n "$(qitem queued pd-p1)" ] || fail "a low plan phase passed the project share cap"
}

# ar-6060: a human ask deduped into a chain left its phases without #requested; the cap then held every ready
# phase 8h (2026-11-25) and held_return sent them back to their rows.
@test "project share: a phase behind the previous phase of its own plan has no share_why at any priority; the first phase of a session's plan and a plan-less item are held" {
  local phase first plain
  share_state() { :; }
  SHARE_STATE='{"full":true,"total":2,"projects":{"game":{"cap":30,"n":2,"full":true}},"sourced":[]}'
  phase='{"slug":"pe-p2","project":"game","priority":"low","from":"board:ar-1","plan":"/p/pe.md","after":"pe-p1"}'
  first='{"slug":"pf-p1","project":"game","priority":"low","from":"session","plan":"/p/pf.md","after":"pe-one"}'
  plain='{"slug":"pe-x","project":"game","priority":"low","from":"board:ar-1","after":"pe-p1"}'
  [ -z "$(share_why "$phase")" ] || fail "the chain phase was held: $(share_why "$phase")"
  [[ "$(share_why "$first")" == "project share: "* ]] || fail "a session plan's first phase passed the cap"
  [[ "$(share_why "$plain")" == "project share: "* ]] || fail "a plan-less item passed the cap"
}

@test "project share: a canary or an agent's urgent on a capped project waits at the cap, as the human's urgent does not" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  share_history 1 1
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  for t in "--from canary --tags canary" "--priority urgent --from session"; do
    agent-queue list --json --state active 2>/dev/null | jq -r 'select(.project == "game") | .slug' | while read -r s; do agent-queue move "$s" done --status cancelled >/dev/null; done
    # shellcheck disable=SC2086 # $t is several words on purpose
    agent-queue add --project game --slug "fleet-$RANDOM" $t "the fleet's own work" >/dev/null
    agent-queue list --json --state active 2>/dev/null | jq -r 'select(.project == "app" and .state != "queued") | .slug' | while read -r s; do agent-queue move "$s" done --status cancelled >/dev/null; done
    agent-queue add --project app --slug "app-$RANDOM" --priority low "fix the app" >/dev/null
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_success
    assert_output --partial 'started game-agent-1: app: '
    assert_output --partial 'held by project share'
    [ -n "$(agent-queue list --json --state active 2>/dev/null | jq -r 'select(.project == "game" and .state == "queued") | .slug')" ] || fail "the $t capped item started past the cap"
  done
}

@test "project share: DISPATCH_PROJECT_SHARE alone names the capped projects; a project tag moves none in, empty is off" {
  two_items
  share_history 1 1
  # A project tag (a stale ladder word on app) puts nothing under the cap: only the conf's list does.
  printf 'app\tlow\n' > "$NOTES_FIXTURE/prios"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: game 1 of 2 items started in 24h, 50% against a 30% cap: full'
  # The negative control: an empty table is off, whatever the tags say.
  DISPATCH_PROJECT_SHARE='' run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  refute_output --partial 'project share'
}

# ar-5372: one table, each project held at its own cap. The one shared cap it replaces counted every
# listed project together, so a project under its own share waited while another was over.
@test "project share: each project is held at its own cap; one under its cap starts while one over its own waits" {
  two_items
  share_history 1 1
  export DISPATCH_PROJECT_SHARE='game:30 app:60'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: game 1 of 2 items started in 24h, 50% against a 30% cap: full'
  assert_output --partial 'project share: app 1 of 2 items started in 24h, 50% against a 60% cap'
  refute_output --partial 'against a 60% cap: full'
  # The negative control: at or under its own share, app is full too.
  DISPATCH_PROJECT_SHARE='game:30 app:50' run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: app 1 of 2 items started in 24h, 50% against a 50% cap: full'
  # A word that is not <project>:<percent> stops loud, never a cap read as off.
  DISPATCH_PROJECT_SHARE='game app:60' run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_failure 78
  assert_output --partial 'DISPATCH_PROJECT_SHARE has "game", not a <project>:<percent> word'
  DISPATCH_PROJECT_SHARE='game:30 app:60 game:50' run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_failure 78
  assert_output --partial 'DISPATCH_PROJECT_SHARE names game twice'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  assert_output --partial 'passed 1 item held by project share: game started 1 of the 2 items in 24h, at or over its 30%'
  [ -n "$(qitem queued fix-game)" ] || fail "the item over its own project's cap started"
}

@test "project share: with only capped work to start the cap lets go, and the fill promotes the capped project's rows too" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-game'
  assert_output --partial 'the project share cap let it go, as nothing else could start (project share: '
  # 2026-12-01: the fill passed a full-share project's rows over (the human: block none): the cap holds starts, never the queue.
  agent-queue move fix-game done --status cancelled >/dev/null
  project app beta "$SANDBOX/repos/app"
  row game human 'fix crash on load' "- [ ] fix crash on load #high $T"
  verdict game human 'fix crash on load' dispatch
  row app human 'fix app crash' "- [ ] fix app crash #low $T"
  verdict app human 'fix app crash' dispatch
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'so the board fills from other projects'
  assert_output --partial 'queued game: '
  assert_output --partial 'started game-agent-1: app: '
  [ -n "$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.project == "game") | .slug')" ] || fail "the capped row was not promoted, or started past the cap"
}

@test "project share: a pass not under the low water that reads the board for committed rows alone never lets the cap go" {
  # The committed-rows read (ar-2911) reaches the board on every pass; the cap lets go only for a fill.
  export DISPATCH_PER_PASS=2 DISPATCH_LOW_WATER=0
  two_items
  agent-queue add --project game --slug fix-game-2 --priority high "fix the game again" >/dev/null
  share_history 1 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  refute_output --partial 'the project share cap let it go'
  [ -n "$(qitem queued fix-game)" ] && [ -n "$(qitem queued fix-game-2)" ] || fail "a share-held item started on a committed-rows pass"
}

# 2026-11-21 (ar-4450): a pass read "fleet share full: ar-4356 (fleet share ...), ucp-1567 (load 28.28 ...
# over the 0.99 pace ...), 22 more" and settled NOOP, a hold by design, while load held the rest.
@test "project share: the share names a held pass only when load held none of its items" {
  local fleet='{"slug":"fix-game","project":"game"}' other='{"slug":"fix-app","project":"app"}'
  # A fleet worker takes the game item and not the app one; this machine's load holds a start here.
  HOST_PROBE=([razer-laptop]=1)
  share_state() { :; }
  line_why() { :; }
  machine_why() { echo "load 28.28 on 28 cores is over the 0.99 pace"; }
  place_host() { [ "$(jq -r .project <<<"$1")" = game ] && [ "${2:-}" != first ] && echo razer-laptop; }
  share_why() { if [ "$(jq -r .project <<<"$1")" = game ]; then echo "project share: game started 3 of 4 starts"; fi; }
  TARGET=4 DRY=0
  unset UNITS_FREE SHARE_LET_GO
  # Load holds the app item and the share the game item: the load names the pass.
  pick_item "$fleet"$'\n'"$other" && fail "an item was picked"
  [[ "$PICK_WHY" == "machine pace: 1 on project share in game, 1 on machine pace; fix-game (project share: "* ]] || fail "a pass load held read: $PICK_WHY"
  # The share holds one project; the tail says what else waits, never "every queue item".
  [[ "$PICK_WHY" == *", 1 other item waits on run units or machine pace" ]] || fail "the tail read: $PICK_WHY"
  assert_equal "$(grep -c 'over the 0.99 pace, and no fleet worker takes it' <<<"$PICK_WHY")" 1
  # The negative control: with the share's item alone held, the share names the pass.
  pick_item "$fleet" && fail "the capped item was picked"
  [[ "$PICK_WHY" == "project share full for game: fix-game (project share: "* ]] || fail "a pass the share alone held read: $PICK_WHY"
}

# 2026-12-01 (ar-7272): two NotReady k3s nodes held every home-config item from 15:00 to 16:46 while starved
# pools held the Unity ones, and the pass named only the Unity items.
@test "a held pass leads with the cause that held the most items and tallies each cause" {
  local hc1='{"slug":"hc-1","project":"home-config"}' hc2='{"slug":"hc-2","project":"home-config"}' db='{"slug":"db-1","project":"game"}'
  HOST_PROBE=()
  share_state() { :; }
  share_why() { :; }
  place_host() { return 1; }
  fleet-shepherd() { echo "infra: k3s nodes red"; }
  overlap_why() { [ "$(jq -r .project <<<"$1")" != game ] || echo "its row overlaps x's, which is running"; }
  TARGET=4 DRY=0 UNITS_FREE=4
  unset SHARE_LET_GO
  # Live work holds the first item, the cluster the next two: the cluster leads, counts first.
  pick_item "$db"$'\n'"$hc1"$'\n'"$hc2" && fail "an item was picked"
  assert_equal "$PICK_WHY" "cluster for home-config: 2 on infra: k3s nodes red in home-config, 1 on live work overlaps in game; db-1 (its row overlaps x's, which is running), hc-1 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), hc-2 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), no item waits on run units or machine pace"
  assert_equal "$(held_clears "$(held_short "$PICK_WHY")")" "Clears when fleet-shepherd infra reads the k3s cluster green"
  # Negative control: one cause alone gets no tally, as before.
  pick_item "$hc1"$'\n'"$hc2" && fail "an item was picked"
  assert_equal "$PICK_WHY" "cluster for home-config: hc-1 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), hc-2 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), no item waits on run units or machine pace"
}

# 2026-11-23 (ar-4499): 86 of 124 fleet Claude starts in 24h went out on the let-go, a light fleet item
# taking the one free unit each pass while other projects' heavy items waited for two.
@test "project share: the cap does not let go onto the run units another project's item waits on" {
  local fleet='{"slug":"fix-game","project":"game"}' heavy='{"slug":"build-app","project":"app","weight":"heavy"}'
  HOST_PROBE=()
  share_state() { :; }
  place_host() { return 1; }
  share_why() { if [ "$(jq -r .project <<<"$1")" = game ]; then echo "project share: game started 3 of 4 starts"; fi; }
  TARGET=4 DRY=0 UNITS_FREE=1 SHARE_LET_GO=1
  # The heavy app item needs 2 units and 1 is free: the light game item, held by the share, waits too.
  pick_item "$heavy"$'\n'"$fleet" && fail "the let-go took the units build-app waits on: $(jq -r .slug <<<"$PICKED")"
  [[ "$PICK_WHY" == "run units: build-app needs 2, 1 free, so the project share cap does not let fix-game go to them; "* ]] || fail "the wait read: $PICK_WHY"
  assert_equal "$PICK_FULL" 1
  # A red cluster holding cluster work: the pass is BLOCKED on it, not a full fleet (ar-7272).
  fleet-shepherd() { echo "infra: k3s nodes red"; }
  pick_item "$heavy"$'\n'"$fleet"$'\n''{"slug":"hc-1","project":"home-config"}' && fail "an item was picked past the cluster"
  [[ "$PICK_WHY" == "cluster for home-config: "* ]] || fail "a pass the cluster held read: $PICK_WHY"
  assert_equal "$PICK_FULL" 0
  unset -f fleet-shepherd
  # Off the let-go pass the share's hold names it, as before.
  SHARE_LET_GO=0 pick_item "$heavy"$'\n'"$fleet" && fail "an item was picked off the let-go pass"
  [[ "$PICK_WHY" == "project share full for game: "* ]] || fail "a pass off the let-go read: $PICK_WHY"
  # A fleet worker's place the let-go still takes: it spends none of this machine's units.
  place_host() { [ "$(jq -r .project <<<"$1")" = game ] && [ "${2:-}" = first ] && echo razer-laptop; }
  pick_item "$heavy"$'\n'"$fleet" || fail "the let-go held a fleet worker's start: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED") $PLACE_HOST" "fix-game razer-laptop"
  # The negative control: with nothing else waiting on the units, the cap lets the capped item go.
  place_host() { return 1; }
  pick_item "$fleet" || fail "the let-go held with nothing else waiting: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")" fix-game
  [[ "$PICK_NOTE" == "; the project share cap let it go, as nothing else could start (project share: "* ]] || fail "the let-go note read: $PICK_NOTE"
  # A heavy item the share holds, or one too heavy for the target, keeps no units.
  pick_item '{"slug":"big-game","project":"game","weight":"heavy"}'$'\n'"$fleet" || fail "a share-held heavy item kept the units: $PICK_WHY"
  TARGET=1 pick_item "$heavy"$'\n'"$fleet" || fail "an item over the target kept the units: $PICK_WHY"
}

# 2026-12-01: the fill left a full-share project's rows on the board but #red and the human's #requested (the human: block none).
@test "project share: a full share's fill promotes every capped row, a plain #urgent one as a #requested one" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row game human 'fix crash on load' "- [ ] fix crash on load #high #requested $T"
  verdict game human 'fix crash on load' dispatch
  row game human 'fix crash on save' "- [ ] fix crash on save #urgent $T"
  verdict game human 'fix crash on save' dispatch
  row app human 'fix app crash' "- [ ] fix app crash #low $T"
  verdict app human 'fix app crash' dispatch
  share_history 1 0
  DISPATCH_PER_PASS=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" fill   # up to the low water, every row
  assert_success
  refute_output --partial "so the board fills from other projects"
  [ -n "$(grep -rl 'fix crash on load' "$AGENT_QUEUE_DIR" 2>/dev/null)" ] || fail "the #requested capped row was left out of the fill"
  [ -n "$(grep -rl 'fix crash on save' "$AGENT_QUEUE_DIR" 2>/dev/null)" ] || fail "the #urgent capped row was left out of the fill"
  [ -n "$(grep -rl 'fix app crash' "$AGENT_QUEUE_DIR" 2>/dev/null)" ] || fail "the app row was left out of the fill"
}

# ar-4912: every `--want` stamps #requested, a session's wind-down leftovers included, so an item an
# agent filed (asker=agent) counts under the cap; the human's own (asker=human) still passes it.
@test "project share: a #requested item an agent filed (asker=agent) waits at the cap; the human's starts" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  share_history 1 1
  agent-queue add --project game --slug follow-up --priority high --tags requested "an agent's follow-up" >/dev/null
  agent-queue set follow-up asker=agent >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  assert_output --partial 'held by project share'
  [ -n "$(qitem queued follow-up)" ] || fail "the agent's #requested item started past the cap"
  # The control: the same item in the human's words passes the cap, with other work still queued.
  agent-queue move fix-app done --status cancelled >/dev/null
  agent-queue add --project app --slug fix-app-2 --priority low "fix the app" >/dev/null
  agent-queue set follow-up asker=human >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: follow-up'
  refute_output --partial 'held by project share'
}

# 2026-12-01: the fill no longer passes a full share's rows over (the human: block none); promote still stamps each row's asker.
@test "project share: a full share's fill promotes the agent's #requested capped row too, and promote stamps the asker by notes' chain event log" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  export DISPATCH_NOTES_INGEST="$SANDBOX/ingest.jsonl" DISPATCH_LOW_WATER=4
  # A session's `--want human` (wind-down) is the agent's; a voice note is the human's. Each row carries
  # its id, which the pick's key and promote's stamp both are, as on the agent board.
  jq -cn '{id: "ga-1", action: "added", want: "human", by: "agent", session_id: "s-1"}' > "$DISPATCH_NOTES_INGEST"
  jq -cn '{id: "ga-2", action: "added", want: "voice"}' >> "$DISPATCH_NOTES_INGEST"
  # A script logs no session either, so a sessionless `--want human` is the human's only with no named tool.
  jq -cn '{id: "ga-3", action: "added", want: "human", by: "fleet-dispatch"}' >> "$DISPATCH_NOTES_INGEST"
  row game human ga-3 "- [ ] retry the probe #high #requested $T <!-- id:ga-3 -->"
  verdict game human ga-3 dispatch
  row game human ga-1 "- [ ] tidy the hook #high #requested $T <!-- id:ga-1 -->"
  verdict game human ga-1 dispatch
  row game human ga-2 "- [ ] fix crash on load #high #requested $T <!-- id:ga-2 -->"
  verdict game human ga-2 dispatch
  row app human 'fix app crash' "- [ ] fix app crash #low $T"
  verdict app human 'fix app crash' dispatch
  share_history 1 0
  DISPATCH_PER_PASS=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  refute_output --partial "so the board fills from other projects"
  local f
  f=$(grep -rl 'tidy the hook' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the agent's #requested capped row was left out of the fill: $output"
  grep -q '^asker: agent$' "$f" || fail "promote did not stamp the agent's row as the agent's: $(cat "$f")"
  f=$(grep -rl 'retry the probe' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the script's #requested capped row was left out of the fill: $output"
  ! grep -q '^asker: human$' "$f" || fail "a script's sessionless #requested row was read as the human's: $(cat "$f")"
  f=$(grep -rl 'fix crash on load' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the human's #requested capped row was left out of the fill: $output"
  grep -q '^asker: human$' "$f" || fail "promote did not stamp the row's asker: $(cat "$f")"
}

# 2026-12-01: held_return sent share-held board items back to their rows (the human: block none): the cap holds starts, never the queue.
@test "project share: held_return returns no board item the cap has held DISPATCH_STARVED_MIN" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash on load' "- [ ] fix crash on load #high $T"
  verdict game human 'fix crash on load' dispatch
  row game human 'fix crash on save' "- [ ] fix crash on save #high $T"
  verdict game human 'fix crash on save' dispatch
  DISPATCH_PER_PASS=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  local old fresh
  old=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("load")) | .slug')
  fresh=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("save")) | .slug')
  [ -n "$old" ] && [ -n "$fresh" ] || fail "the fill queued no item for each row"
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued "$old")"
  export DISPATCH_STARVED_MIN=60 ACCT_FLEET_CAP=0
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'to its board row'
  [ -n "$(agent-queue list --json --state active 2>/dev/null | jq -r --arg s "$old" 'select(.slug == $s) | .slug')" ] || fail "the share-held item left the queue"
  [ -n "$(agent-queue list --json --state active 2>/dev/null | jq -r --arg s "$fresh" 'select(.slug == $s) | .slug')" ] || fail "the fresh item left the queue"
}

@test "project share: the canary top-up names the full projects, so a Claude lane skips those alone" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_CANARY_KEEP=2
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: 1 queued'"
  # A Claude canary the cap holds keeps no lane busy, so it is not counted.
  agent-queue add --project game --slug ca-held --from canary --tags canary "a claude canary" >/dev/null
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'canary top-up (keep 2, 0 queued, 2 wanted, Claude lanes skip the full share of game): canary: 1 queued'
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 2 --off-claude game'
  # The negative control: the cap off, the same pass asks for every lane.
  rm "$SANDBOX/bench.calls"
  DISPATCH_PROJECT_SHARE='' run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 2'
}

# Ask GDUmQQ (ar-4554): a canary on a harness with its own source spends no Claude session, as a trainee start does not.
@test "project share: a canary pinned to a harness with its own source passes the cap; a Claude one waits" {
  local full sourced claude plain
  share_state() { :; }
  SHARE_STATE='{"full":true,"total":2,"projects":{"game":{"cap":30,"n":2,"full":true}},"sourced":["codex"]}'
  sourced='{"slug":"ca-cx","project":"game","agent":"codex","from":"canary","tags":"canary"}'
  claude='{"slug":"ca-cl","project":"game","agent":"claude","from":"canary","tags":"canary"}'
  plain='{"slug":"fix-cx","project":"game","agent":"codex","tags":""}'
  [ -z "$(share_why "$sourced")" ] || fail "the sourced canary was held: $(share_why "$sourced")"
  [[ "$(share_why "$claude")" == "project share: "* ]] || fail "the Claude canary passed the cap"
  [[ "$(share_why "$plain")" == "project share: "* ]] || fail "a plain item on a sourced harness passed the cap"
  # pr_queue_depth applies the same test.
  runnable() { printf '%s\n' "$sourced" "$claude" "$plain"; }
  assert_equal "$(queue_depth)" 1
}

@test "min_live: a short class's heavy item that waits on run units keeps them from a light item of the other class" {
  five_of_six_units
  min_live_classes 1
  agent-queue add --project game --slug big-game --priority high --tags gamework --weight heavy "big game"
  agent-queue add --project game --slug small-rest --priority high --weight light "small rest"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'wait for big-game, its class under min_live'
  assert_not_called 'wt new'
  [ -n "$(qitem queued small-rest)" ] || fail "the light item took the units the short class's item waits for"
  [ -n "$(qitem queued big-game)" ] || fail "the heavy item left the queue"
}

@test "min_live: with no minimum the light item starts past the heavy one that does not fit (negative control)" {
  five_of_six_units
  min_live_classes 0
  agent-queue add --project game --slug big-game --priority high --tags gamework --weight heavy "big game"
  agent-queue add --project game --slug small-rest --priority high --weight light "small rest"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running small-rest)" ] || fail "the light item did not start"
  [ -n "$(qitem queued big-game)" ] || fail "the heavy item started past the unit budget"
}

@test "min_live: a class at its minimum of live sessions keeps no units" {
  five_of_six_units
  min_live_classes 1
  sed -i '/^mode:/a tags: gamework' "$AGENT_QUEUE_DIR"/running/*-l1.md
  agent-queue add --project game --slug big-game --priority high --tags gamework --weight heavy "big game"
  agent-queue add --project game --slug small-rest --priority high --weight light "small rest"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running small-rest)" ] || fail "the light item waited for a class already at its minimum"
}

# 2026-11-23: the judge ran only inside the board fill, so a pass a gate held judged nothing and
# 1,855 rows waited unjudged behind a flapping k3s red and the load gate.
@test "a pass a gate holds still judges the new rows, and starts nothing" {
  game_ready
  row game human 'add a new map' "- [ ] add a new map $T"
  stub fleet-assess '[ "$1" = --github ] && echo "github: 10/5000 REST calls left, resets 13:00, LOW"; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'LOW'
  assert_called 'judge called'
  assert_not_called 'wt new'
}

# ar-6531: agent-runtime read 77% of starts against its cap (2026-11-25) with no way to see which door
# each start came through. SHARE_JQ is the one home of what counts; share_door_of names the door.
@test "project share: share_door_of names each start's door; red, continuation, a sourced canary and the human's own pass a full share, a plain item, an agent's #requested and a Claude canary are held and start only as let-go" {
  local it want got
  share_state() { :; }
  SHARE_STATE='{"full":true,"total":2,"projects":{"game":{"cap":30,"n":2,"full":true}},"sourced":["agy"]}'
  while IFS='|' read -r want it; do
    got=$(share_door_of "$it")
    [ "$got" = "$want" ] || fail "door of $it: wanted $want, got $got"
    if [ "$want" = let-go ]; then
      [[ "$(share_why "$it")" == "project share: "* ]] || fail "a gated item passed the full share: $it"
    else
      [ -z "$(share_why "$it")" ] || fail "a $want item was held: $(share_why "$it")"
    fi
  done <<'ITEMS'
red|{"slug":"a","project":"game","tags":"red watch"}
continuation|{"slug":"b","project":"game","pr":"o/game#1"}
continuation|{"slug":"b2","project":"game","requeued":"2026-11-29T10:00:00Z"}
canary|{"slug":"c","project":"game","from":"canary","tags":"canary","agent":"agy"}
let-go|{"slug":"d","project":"game","from":"canary","tags":"canary"}
let-go|{"slug":"e","project":"game","tags":"requested","asker":"agent"}
human|{"slug":"f","project":"game","tags":"requested"}
human|{"slug":"g","project":"game","priority":"urgent","from":"human"}
let-go|{"slug":"g2","project":"game","priority":"urgent","from":"session"}
let-go|{"slug":"h","project":"game","priority":"high","from":"board:ar-1"}
ITEMS
  [ "$(SPRINT_PASS=1 HUMAN_PASS=1 share_door_of '{"slug":"h","project":"game"}')" = sprint ] || fail "a sprint floor start is not sprint"
  [ "$(HUMAN_PASS=1 share_door_of '{"slug":"h","project":"game"}')" = "human floor" ] || fail "a human floor start is not human floor"
  [ "$(TRAINEE_PASS=1 share_door_of '{"slug":"h","project":"game"}')" = trainee ] || fail "a trainee floor start is not trainee"
  SHARE_STATE='{"full":false,"total":2,"projects":{"game":{"cap":90,"n":1,"full":false}}}'
  [ "$(share_door_of '{"slug":"h","project":"game"}')" = gated ] || fail "an item under its cap is not gated"
}

@test "project share: a pass's start records its door; headroom splits a project's starts by door, hand starts and --running adds on their own line; a requeue drops the door" {
  two_items
  share_history 1 1
  agent-queue add --project game --slug by-hand "a hand start" >/dev/null
  agent-queue move by-hand running >/dev/null; agent-queue set by-hand origin=hand >/dev/null
  export DISPATCH_PROJECT_SHARE=game:90
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: game 2 of 3 items started in 24h'
  assert_output --partial '    through the cap: none; passed it: none'
  assert_output --partial '    outside a pass: hand 1, running add 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-game'
  assert_equal "$(qfield "$(qitem running fix-game)" share_door)" gated
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial '    through the cap: gated 1; passed it: none'
  assert_output --partial '    outside a pass: hand 1, running add 1'
  # Back in the queue, the next start records its own door.
  agent-queue move fix-game queued >/dev/null
  assert_equal "$(qfield "$(qitem queued fix-game)" share_door)" ""
}

# A sprint locked `--slots N` (the feed's `slots`) runs at most N of its `sprint` items at once: the next waits
# for one to end, while another project's item takes the start; under the slots, or locked without them, it starts.
@test "sprint slots: a sprint running its 3 slots holds its 4th row; without slots, or under them, the row starts" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  local i
  for i in 1 2 3; do
    started_item "sp-$i" "lab:game-agent-l$i" '' '' "board:game:sp-$i"
    sed -i "/^mode:/a tags: sprint" "$AGENT_QUEUE_DIR"/running/*-sp-$i.md
    sed -i 's/^agent: claude/agent: claude\nby: dispatch/' "$AGENT_QUEUE_DIR"/running/*-sp-$i.md
  done
  printf 'game-agent-l1\ngame-agent-l2\ngame-agent-l3\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  sprints() { jq -nc --argjson s "$1" '[{project: "game", queued: false, slots: $s,
    tasks: ([range(1; 4) | {id: "sp-\(.)", state: "doing"}] + [range(4; 6) | {id: "sp-\(.)", state: "open"}])}]' > "$NOTES_FIXTURE/board.sprints"; }
  sprints 3
  agent-queue add --project game --slug sp-4 --priority high --tags sprint --from board:game:sp-4 "sprint row 4" >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'queue item sp-4 waits: sprint slots: the open sprint of game runs 3 of its 3 (notes projects --commit --slots)'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started [^ ]+: app: fix-app'
  refute_output --partial ': game: sp-4'
  [ -n "$(qitem queued sp-4)" ] || fail "the 4th sprint row started past the sprint's 3 slots"
  # Negative control: the same sprint locked without slots starts the row as before.
  sprints null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started [^ ]+: game: sp-4'
  refute_output --partial 'sprint slots'
  # Under its slots (2 of the 3 live), the next row starts.
  sprints 3
  printf 'game-agent-l1\ngame-agent-l2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue add --project game --slug sp-5 --priority high --tags sprint --from board:game:sp-5 "sprint row 5" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started [^ ]+: game: sp-5'
  # A red sprint row passes full slots, as it passes the project share.
  printf 'game-agent-l1\ngame-agent-l2\ngame-agent-l3\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue add --project game --slug sp-red --priority high --tags "sprint red" --from board:game:sp-4 "sprint red row" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  refute_output --partial 'sp-red waits: sprint slots'
  assert_output --partial 'sp-red'
}
