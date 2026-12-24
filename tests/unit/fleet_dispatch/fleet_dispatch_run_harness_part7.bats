#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 188 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'
load 'fleet_dispatch_run_harness_part2'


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
  # the stuck count (hostrows.rs) is one ssh per worker and the bar reads no stuck, so the snapshot leaves it null.
  jq -e '.[0].stuck == null' "$snap" >/dev/null || fail "the snapshot counted stuck items: $(cat "$snap")"
  [ -z "$(ls "${snap%/*}" | grep '^hosts\.json\.')" ] || fail "a temp file was left behind: $(ls "${snap%/*}")"
}


# ar-7915: a pass wrote hosts.json only at its end, so a cleared store conflict stayed on the bar for a 23-minute pass.
@test "a kick that probed the workers rewrites the hosts snapshot, each row with a numeric probed epoch, beside a pass too; one held by the start phase leaves it" {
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
  # ar-8793: a kick beside a pass outside its start phase (the mark names the kick itself, exec'd under the held lock)
  # writes its probe too: the pass's own write may be half an hour off, past the bar's stale mark.
  mkdir -p "$FLEET_DISPATCH_DIR"
  echo '[]' > "$snap"
  run flock "$FLEET_DISPATCH_DIR/.lock" bash -c 'echo $$ > "$1/.beside-open"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  refute_output --partial 'a pass is in its start phase'
  assert_equal "$(jq -c '[.[] | .name]' "$snap")" '["razer-laptop","state"]'
  assert_equal "$(jq -c '.[0].probed' "$snap")" 1764650000
  # Negative control: a kick held by a pass in its start phase (no .beside-open) probes nothing and leaves it.
  echo '[]' > "$snap"
  rm -f "$FLEET_DISPATCH_DIR/.beside-open"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_output --partial 'a pass is in its start phase'
  assert_equal "$(cat "$snap")" '[]'
}


# ar-8793: a pass wrote hosts.json only at its end, so a pass the unit killed at RuntimeMaxSec, or still in its judge,
# wrote none: on 2026-12-10 the bar dropped every worker's slot for an hour while dispatch kept starting work.
@test "a pass writes the hosts snapshot right after its probe, a dead worker's row naming it unreachable" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50 0 1 - 1764640000 1764650000'
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  assert_equal "$(jq -r '.[0].why' "$snap")" 'razer-laptop did not answer over ssh'
  # The write follows the probe (room), ahead of the starts and the judge, so a pass that never reaches its end wrote it.
  local steps; steps=$(grep -o 'pass steps: .*' <<<"$output") || fail "no pass steps line: $output"
  [[ $steps == *", room "*"s, hosts "*"s, "*"rest ("*", judge "* ]] || fail "the hosts snapshot was not written after the probe: $steps"
  # Negative control: no hosts step ahead of the probe.
  [[ $steps != *", hosts "*", room "* ]] || fail "the hosts snapshot was written before the probe: $steps"
}


@test "a pass's end write reuses its probe write's failure rates, and leaves a snapshot a kick wrote since" {
  hosts_write() { echo "hosts_write $*" >> "$BATS_TEST_TMPDIR/writes"; }
  mkdir -p "${HOSTS_SNAP%/*}"
  echo '[]' > "$HOSTS_SNAP"
  stat -c %.9Y "$HOSTS_SNAP" > "$HOSTS_SNAP.pass"
  hosts_end_write
  assert_equal "$(cat "$BATS_TEST_TMPDIR/writes")" 'hosts_write --kick'
  [ ! -e "$HOSTS_SNAP.pass" ] || fail "the end write left the probe write's mark for the next pass"
  # A kick beside the pass wrote since: its probe is newer, so the end write leaves it.
  : > "$BATS_TEST_TMPDIR/writes"
  stat -c %.9Y "$HOSTS_SNAP" > "$HOSTS_SNAP.pass"
  touch -d '+1 second' "$HOSTS_SNAP"
  hosts_end_write
  assert_equal "$(cat "$BATS_TEST_TMPDIR/writes")" ''
  # Negative control: a pass whose write after the probe did not land (no mark) writes it whole, fresh rates and all.
  hosts_end_write
  assert_equal "$(cat "$BATS_TEST_TMPDIR/writes")" 'hosts_write '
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
  mask_sid "$NOTES_FIXTURE/calls.log"
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu AGENT_QUEUE_SID=SID ${PINNED_ENV}"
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
  pull=$(grep -n '^systemd-run --user --wait --quiet --collect store-sync$' "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d: -f1)
  wtnew=$(grep -n '^wt new --host razer-laptop' "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d: -f1)
  [ -n "$pull" ] && [ -n "$wtnew" ] && [ "$pull" -lt "$wtnew" ] || fail "the worker's pull did not run before wt new (pull=$pull wt=$wtnew)"
  # NEGATIVE CONTROL: a plan the worker already holds costs no pull.
  : > "$NOTES_FIXTURE/calls.log"
  agent-queue add --project game --slug fix-hud --priority high "Fix the hud" >/dev/null
  sed -i "/^mode:/a plan: $plan" "$(qitem queued fix-hud)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-hud --host razer-laptop
  assert_success
  wtnew=$(grep -n '^wt new --host razer-laptop' "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d: -f1)
  [ -n "$wtnew" ] && [ "$(head -n "$wtnew" "$NOTES_FIXTURE/calls.log" | grep -c '^systemd-run ')" = 0 ] || fail "a plan on the worker still pulled before the pane: $(cat "$NOTES_FIXTURE/calls.log")"
  # A plan outside the store's plans is no store file: the start does not wait on a sync that never carries it.
  printf '# plan\n' > "$HOME/loose-plan.md"
  agent-queue add --project game --slug fix-bar --priority high "Fix the bar" >/dev/null
  sed -i "/^mode:/a plan: $HOME/loose-plan.md" "$(qitem queued fix-bar)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-bar --host razer-laptop
  assert_success
}


# ar-9037: a validate item stacked on unity-core-harness#49, which no machine has cloned, was cut in its project's repo
# (~/.dotfiles), where the PR head is no commit, and failed wt new every pass, ending each start round.
@test "a stacked item waits when this machine has no checkout of its PR's repo (ar-9037)" {
  project game beta "$SANDBOX/repos/game"
  mkdir -p "$SANDBOX/repos/game"; git init -q "$SANDBOX/repos/game"
  git -C "$SANDBOX/repos/game" remote add origin git@github.com:Org/game.git
  run own_checkout_why '{"slug":"v","project":"game","stacked_on":"base=Org/harness#49"}'
  assert_output "this machine has no checkout of Org/harness, whose open PR #49 it is stacked on"
  # NEGATIVE CONTROLS: stacked on its own repo's PR, or on a repo the map gives a checkout of here, it starts here.
  run own_checkout_why '{"slug":"v","project":"game","stacked_on":"base=Org/game#49"}'
  assert_output ''
  project harness alpha "$SANDBOX/repos/harness"
  mkdir -p "$SANDBOX/repos/harness"; git init -q "$SANDBOX/repos/harness"
  git -C "$SANDBOX/repos/harness" remote add origin git@github.com:Org/harness.git
  run own_checkout_why '{"slug":"v","project":"game","stacked_on":"base=Org/harness#49"}'
  assert_output ''
}
