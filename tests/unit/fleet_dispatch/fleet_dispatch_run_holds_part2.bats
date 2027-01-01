#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405): each part is about 340 s of main run 48312435948's times, well under the 600 s shard guard.
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.

load 'fleet_dispatch_run_holds'

# 2026-11-19: red ar-3613 (vaultwarden-backup-fresh) went to razer-laptop, which had none of the watch state.
# Since ar-12653 a watch or alert red goes by room (the holder pushes watch state, recheck runs on it);
# a red with neither tag (runner, unit, logs) still needs this machine's logs and units.
@test "a red queue item with no watch or alert tag is never placed on a fleet worker: its evidence is this machine's" {
  red_held_machine
  worker '2.0 16 1 50'
  agent-queue add --project game --slug red-vault --priority urgent --tags 'red cause:ab12' "fix(runner): vault went red" >/dev/null
  # Held here, the red waits for this machine with a worker open: no floor starts it past the hold.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'red-vault (fleet-assess says HOLD'
  assert_output --partial 'and no fleet worker takes it)'
  assert_not_called 'wt new'
  # The machine clear and the account under its pace, the red starts here, still not on the worker.
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  stub fleet-assess 'exit 0'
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
  # The fixture board row is not under test: the early promote would queue it and start it with the item, so the board starts empty.
  : > "$NOTES_FIXTURE/rows.game.human"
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
  run_room 2
  game_ready
  : > "$NOTES_FIXTURE/rows.game.human"   # no board row: the items under test are the pass's only starts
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
  link=$(grep -n "exec env 'claude-acct' 'link'" "$log" | awk 'NR<=1' | cut -d: -f1)
  wtnew=$(grep -n '^wt new --host razer-laptop' "$log" | tail -1 | cut -d: -f1)
  pull=$(grep -n '^systemd-run --user --wait --quiet --collect store-sync$' "$log" | awk 'NR<=1' | cut -d: -f1)
  [ -n "$link" ] && [ -n "$wtnew" ] && [ -n "$pull" ] || fail "no launch or pull in the calls (link=$link wt=$wtnew pull=$pull)"
  # No full sync inside either launch, one before them, and one between the launches and the worker's one pull.
  assert_equal "$(awk -v l="$link" -v w="$wtnew" 'NR > l && NR < w && /^store-sync *$/' "$log" | wc -l)" 0
  assert_equal "$(awk -v l="$link" 'NR < l && /^store-sync *$/' "$log" | wc -l)" 1   # the round's push: this pass fills after its starts
  assert_equal "$(awk -v w="$wtnew" -v p="$pull" 'NR > w && NR < p && /^store-sync *$/' "$log" | wc -l)" 1
  assert_equal "$(grep -c '^systemd-run --user --wait --quiet --collect store-sync$' "$log")" 1
  [ -n "$(qitem running fix-menu)" ] && [ -n "$(qitem running fix-sound)" ] || fail "both items are not running"
}

# ar-13229: each round waited out its own push after and pulls before the next one picked, 30% of a round's seconds.
@test "a pass's next round starts beside the push and pull of the round before it, on that round's opening push (ar-13229)" {
  run_room 0
  game_ready
  : > "$NOTES_FIXTURE/rows.game.human"   # no board row: the items under test are the pass's only starts
  WORKER_MEM=$(mem_slots 1) worker '2.0 16 1 50'   # room for one start, so the second is a round of its own
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue add --project game --slug fix-sound --priority high "Fix the sound" >/dev/null
  mkfifo "$NOTES_FIXTURE/gate"
  sed "s/^mem .*/$(mem_slots 3)/" "$NOTES_FIXTURE/ssh.probe" > "$NOTES_FIXTURE/ssh.probe.room"
  # The first launch makes room and wakes the pass; the second opens the gate the first round's push after waits at.
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"
if mkdir "$NOTES_FIXTURE/launched" 2>/dev/null; then
  mv "$NOTES_FIXTURE/ssh.probe.room" "$NOTES_FIXTURE/ssh.probe"
  echo "1796000000 test: a session closed" > "$FLEET_DISPATCH_DIR/.wake"
  echo "game-agent-1"
else
  command -p timeout 30 bash -c "echo go > \"\$1\"" _ "$NOTES_FIXTURE/gate" || :
  echo "game-agent-2"
fi'
  stub store-sync 'echo "store-sync $*" >> "$NOTES_FIXTURE/calls.log"
[ $# -eq 0 ] && [ -d "$NOTES_FIXTURE/launched" ] && mkdir "$NOTES_FIXTURE/held" 2>/dev/null || exit 0
read -r _ < "$NOTES_FIXTURE/gate"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'a wake landed during the pass'\''s starts (1796000000 test: a session closed)'
  [ -d "$NOTES_FIXTURE/held" ] || fail "no push after the first launch waited at the gate"
  [ -n "$(qitem running fix-menu)" ] && [ -n "$(qitem running fix-sound)" ] || fail "both items are not running"
  # Rounds one after another leave the gate shut until the push times out, which says it did not confirm.
  refute_output --partial 'did not confirm'
  assert_equal "$(grep -c 'before their panes' <<<"$output")" 1
  assert_equal "$(grep -c 'after their starts' <<<"$output")" 2
  assert_equal "$(grep -c 'round steps: 1 starts' <<<"$output")" 2
  local log=$NOTES_FIXTURE/calls.log second pull
  second=$(grep -n '^wt new --host razer-laptop ' "$log" | awk 'NR==2' | cut -d: -f1)
  pull=$(grep -n '^systemd-run --user --wait --quiet --collect store-sync$' "$log" | awk 'NR==1' | cut -d: -f1)
  [ -n "$second" ] && [ -n "$pull" ] && [ "$second" -lt "$pull" ] || fail "the second start (line $second) waited for the first round's pull (line $pull)"
}

# ar-9010: a round's logged lines covered 3 of its 10 minutes, and no line named the host of its slowest launch.
@test "a 2-start round says each phase's seconds and the item and host of its slowest launch, and stats --kick reads them (ar-9010)" {
  run_room 2
  game_ready
  : > "$NOTES_FIXTURE/rows.game.human"   # no board row: the items under test are the pass's only starts
  worker '2.0 16 1 50'
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue add --project game --slug fix-sound --priority high "Fix the sound" >/dev/null
  # fix-sound's wt new is the slow one (command -p: the sandbox stubs sleep).
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; case "$WT_NEW_CMD" in *AGENT_QUEUE_ITEM=fix-sound*) command -p sleep 2 ;; esac; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'start steps for fix-menu on razer-laptop: lock '
  assert_output --regexp 'round steps: 2 starts, pick [0-9]+s, push before [0-9]+s, launches [0-9]+s \(slowest fix-sound on razer-laptop\), finish [0-9]+s; [0-9]+s in all; beside the next round: push after [0-9]+s, pull [0-9]+s \(slowest razer-laptop\); by host: (launch razer-laptop [0-9]+s, pull razer-laptop [0-9]+s|pull razer-laptop [0-9]+s, launch razer-laptop [0-9]+s)'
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
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; exit 0'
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
  [ -z "$(grep '^wt new ' "$NOTES_FIXTURE/calls.log" | grep -v -- '--host ')" ] || fail "a start ran on this machine under a fleet-assess HOLD"
}
