#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405): each part is about 340 s of main run 48312435948's times, well under the 600 s shard guard.
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.

load 'fleet_dispatch_run_holds'

# 2026-11-19: red ar-3613 (vaultwarden-backup-fresh) went to razer-laptop, which has no NAS mount,
# no home-k3s kubeconfig and none of the watch state, so the session could not run its probe.
@test "a red queue item is never placed on a fleet worker: its probe and evidence are this machine's" {
  red_held_machine
  worker '2.0 16 1 50'
  agent-queue add --project game --slug red-vault --priority urgent --tags 'red watch cause:ab12' "check(watch): vault tripped" >/dev/null
  # Held here, the red waits for this machine with a worker open: no floor starts it past the hold.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'red-vault (fleet-assess says HOLD'
  assert_output --partial 'and no fleet worker takes it)'
  assert_not_called 'wt new'
  # The machine clear and the account under its pace, the red starts here, still not on the worker.
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  stub fleet-assess '[ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  acct alt:ok:/home/u/.claude-personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item red-vault'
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
  export ACCT_FLEET_CAP=2   # the round holds the two starts; the board's top-up row waits for the next pass
  game_ready
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue add --project game --slug fix-sound --priority high "Fix the sound" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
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

# ar-9010: a round's logged lines covered 3 of its 10 minutes, and no line named the host of its slowest launch.
@test "a 2-start round says each phase's seconds and the item and host of its slowest launch, and stats --kick reads them (ar-9010)" {
  export ACCT_FLEET_CAP=2
  game_ready
  worker '2.0 16 1 50'
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue add --project game --slug fix-sound --priority high "Fix the sound" >/dev/null
  # fix-sound's wt new is the slow one (command -p: the sandbox stubs sleep).
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; case "$WT_NEW_CMD" in *AGENT_QUEUE_ITEM=fix-sound*) command -p sleep 2 ;; esac; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'start steps for fix-menu on razer-laptop: lock '
  assert_output --regexp 'round steps: 2 starts, pick [0-9]+s, push before [0-9]+s, launches [0-9]+s \(slowest fix-sound on razer-laptop\), finish [0-9]+s, push after [0-9]+s, pull [0-9]+s \(slowest razer-laptop\); [0-9]+s in all; by host: (launch razer-laptop [0-9]+s, pull razer-laptop [0-9]+s|pull razer-laptop [0-9]+s, launch razer-laptop [0-9]+s)'
  local line phases=0 n launches all queue
  line=$(grep -o 'round steps: .*' <<<"$output")
  launches=$(sed -E 's/.*launches ([0-9]+)s.*/\1/' <<<"$line")
  all=$(sed -E 's/.*; ([0-9]+)s in all.*/\1/' <<<"$line")
  [ "$launches" -ge 2 ] || fail "the slow launch took 2 s, so the launches phase cannot be $launches s: $line"
  for n in $(sed -E 's/^round steps: 2 starts, //; s/ \(slowest [^)]*\)//g; s/; [0-9]+s in all.*//' <<<"$line" | grep -oE '[0-9]+s' | tr -d s); do phases=$(( phases + n )); done
  [ "$(( all - phases ))" -le 2 ] && [ "$(( phases - all ))" -le 2 ] || fail "the phases add up to $phases s, not the round's $all s: $line"
  # The pass's own queue step holds the round and little else, so the line covers it within 2 s.
  queue=$(grep -oE 'queue \(2 started\) [0-9]+s' <<<"$output" | grep -oE '[0-9]+s$' | tr -d s)
  [ -n "$queue" ] && [ "$(( queue - all ))" -le 2 ] && [ "$(( all - queue ))" -le 2 ] || fail "the round's $all s is not within 2 s of the pass's queue step ($queue s)"
  # stats --kick reads the round from its record.
  mkdir -p "$AGENTCTL_STATE_DIR/fleet-dispatch-kick"; : > "$AGENTCTL_STATE_DIR/fleet-dispatch-kick/activity.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --kick 1
  assert_success
  assert_equal "$(jq -r '.round_steps.rounds' <<<"$output")" 1
  assert_equal "$(jq -r '.round_steps.hosts["razer-laptop"].launch.n' <<<"$output")" 1
  [ "$(jq -r '.round_steps.hosts["razer-laptop"].launch.p50_s' <<<"$output")" -ge 2 ] || fail "stats --kick lost the slow launch: $output"
  assert_equal "$(jq -r '.round_steps.phases | keys | join(",")' <<<"$output")" 'finish,launches,pick,pull,push_after,push_before'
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
