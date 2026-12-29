#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.
# shard-seconds: 374 (the sum of its tests' times in main run 48312435948, split off a file the table weighed higher; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

# 2026-12-01 (ar-7272): two NotReady k3s nodes held every home-config item from 15:00 to 16:46 while starved
# pools held the Unity ones, and the pass named only the Unity items.
@test "a held pass leads with the cause that held the most items and tallies each cause" {
  local hc1='{"slug":"hc-1","project":"home-config"}' hc2='{"slug":"hc-2","project":"home-config"}' db='{"slug":"db-1","project":"game"}'
  HOST_PROBE=()
  place_host() { return 1; }
  fleet-shepherd() { echo "infra: k3s nodes red"; }
  own_checkout_why() { [ "$(jq -r .project <<<"$1")" != game ] || echo "this machine has no checkout of x"; }
  TARGET=4 DRY=0 UNITS_FREE=4
  # No checkout holds the first item, the cluster the next two: the cluster leads, counts first.
  pick_item "$db"$'\n'"$hc1"$'\n'"$hc2" && fail "an item was picked"
  assert_equal "$PICK_WHY" "cluster for home-config: 2 on infra: k3s nodes red in home-config, 1 on no checkout here in game; db-1 (this machine has no checkout of x, and no fleet worker with one takes it now), hc-1 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), hc-2 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), no item waits on run units or machine pace"
  hold_for 90 "$PICK_WHY"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_output --partial "Clears when fleet-shepherd infra reads the k3s cluster green"
  # Negative control: one cause alone gets no tally, as before.
  pick_item "$hc1"$'\n'"$hc2" && fail "an item was picked"
  assert_equal "$PICK_WHY" "cluster for home-config: hc-1 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), hc-2 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), no item waits on run units or machine pace"
}

# ar-9741: can-we-right-merry-moler-p2 was OOM-killed twice on hp-victus (oom_killed, ar-9026) and needed a hand start
# elsewhere. An item settle_item marked `oom:` goes to another worker with room, or to none.
@test "placement skips the worker an item's run was OOM-killed on, not one it was lost on to a reboot" {
  export FLEET_HOSTS_JSON=$'{"name":"hp-victus","place":true,"local":false,"repos":["REPO"]}\n{"name":"razer-laptop","place":true,"local":false,"repos":["REPO"]}'
  FLEET_HOSTS_JSON=${FLEET_HOSTS_JSON//REPO/$SANDBOX/repos/game}
  project game beta "$SANDBOX/repos/game"
  HOST_PROBE=([hp-victus]="0.5 16 1 50" [razer-laptop]="0.5 16 1 50")
  HOST_KIT=([hp-victus]=claude [razer-laptop]=claude) HOST_ROOM=([hp-victus]='9 0 50 1 room' [razer-laptop]='5 0 30 1 room') HOST_TAKEN=()
  ACCT_RC=0 ACCT_ROWS='{"accounts":[],"sources":[]}'
  run place_host '{"slug":"fix-crash","project":"game","lost":"hp-victus sid-a","oom":"hp-victus"}'
  assert_success
  assert_output razer-laptop
  # negative control: a run lost to a reboot leaves no oom:, and the roomier hp-victus takes it again
  run place_host '{"slug":"fix-crash","project":"game","lost":"hp-victus sid-a"}'
  assert_success
  assert_output hp-victus
  # oom: is a list (one host each OOM kill): a run killed on both workers is placed on neither
  run place_host '{"slug":"fix-crash","project":"game","oom":"razer-laptop hp-victus"}'
  assert_failure
  HOST_KIT[razer-laptop]=''
  run place_host '{"slug":"fix-crash","project":"game","oom":"hp-victus"}'
  assert_failure
}

# ar-9741 review of #5894: the lease holder's own start (pick_item) took an item OOM-killed on this machine,
# for the worker it was killed on can hold the lease later.
@test "the lease holder does not start here an item OOM-killed on this machine, and a worker with room takes it" {
  export FLEET_HOST=hp-victus
  HOST_PROBE=()
  place_host() { return 1; }
  TARGET=4 DRY=0 UNITS_FREE=4
  pick_item '{"slug":"fix-crash","project":"game","lost":"hp-victus sid-a","oom":"hp-victus"}' && fail "it started here, where its run was OOM-killed"
  assert_equal "$PICK_WHY" "oom-killed here: fix-crash (its run was OOM-killed on hp-victus, and no other fleet worker takes it (agent-queue set fix-crash oom= clears it)), no item waits on run units or machine pace"
  assert_equal "$PICK_FULL" 0
  # A worker with room takes it.
  place_host() { [ -z "${2:-}" ] && echo razer-laptop; }
  pick_item '{"slug":"fix-crash","project":"game","oom":"hp-victus"}' || fail "no worker took it: $PICK_WHY"
  assert_equal "$PLACE_HOST" razer-laptop
  # Negative control: a run OOM-killed on another worker starts here as any other.
  place_host() { return 1; }
  pick_item '{"slug":"fix-crash","project":"game","oom":"razer-laptop"}' || fail "an item OOM-killed elsewhere waited: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")|$PLACE_HOST" 'fix-crash|'
  # oom: is a list: this machine anywhere in it holds the start here.
  pick_item '{"slug":"fix-crash","project":"game","oom":"razer-laptop hp-victus"}' && fail "it started here, second in its oom: list"
  pick_item '{"slug":"fix-crash","project":"game","oom":"hp-victus-2"}' || fail "a host whose name starts with this one's held it: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")|$PLACE_HOST" 'fix-crash|'
}

# ar-11286: a red only the lease holder can run, OOM-killed there, waited until someone read the pass output.
@test "an item held on gate oom that no worker ever takes asks the human once and waits on that ask" {
  export FLEET_HOST=hp-victus
  HOST_PROBE=()
  holder_takes() { :; }
  place_host() { return 1; }
  TARGET=4 DRY=0 UNITS_FREE=4
  agent-queue add --project game --slug fix-crash "fix the crash" >/dev/null
  agent-queue set fix-crash "oom=hp-victus razer-laptop" >/dev/null
  item() { agent-queue show fix-crash --json; }
  asks() { agent-ask list --all --open | grep -c . || true; }

  # A dry pass asks nobody.
  DRY=1
  pick_item "$(item)" && fail "a dry pass picked it"
  assert_equal "$(asks)" 0
  DRY=0
  # A worker that is only full takes it later, so nobody is asked.
  host_takers() { echo cachyos-rog; }
  pick_item "$(item)" && fail "it started here"
  assert_equal "$(asks)" 0
  # No worker ever takes it: one approval ask, the item held on it, and only this machine leaves oom:.
  host_takers() { :; }
  local stale; stale=$(item)
  pick_item "$stale" && fail "it started here"
  local id; id=$(item | jq -r .ask)
  assert_equal "$(asks)" 1
  run agent-ask show "$id"
  assert_line 'kind: approval'
  assert_line 'blocker: fleet-dispatch/game:oom-killed-here-fix-crash'
  assert_equal "$(item | jq -r .tags)" "ask:$id=retry+close"
  assert_equal "$(item | jq -r .oom)" razer-laptop
  run agent-queue list --json --state queued
  assert_output --partial "ask:$id=retry+close (pending)"
  # A later round of the same pass still holds the item as it was: no new ask.
  pick_item "$stale" && fail "the stale item started here"
  assert_equal "$(asks)" 1
  # A second item's kill is its own ask, with its own answer.
  agent-queue add --project game --slug fix-two "fix the other crash" >/dev/null
  agent-queue set fix-two oom=hp-victus >/dev/null
  pick_item "$(agent-queue show fix-two --json)" && fail "it started here"
  assert_equal "$(asks)" 2
  refute [ "$(agent-queue show fix-two --json | jq -r .ask)" = "$id" ]

  # An approval: no agent answers it.
  run agent-ask answer "$id" retry
  assert_failure 4
  # The human's answer releases it, and nothing holds it off this machine.
  ( export SETTINGS_OVERRIDES=/dev/null AGENT_CALLER_FAKE='{"kind":"human"}'; agent-ask answer "$id" retry && agent-ask deliver --all ) >/dev/null 2>&1
  pick_item "$(item)" || fail "the answered item still waits: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")|$PLACE_HOST" 'fix-crash|'
}

# ar-11624: each pick of a round read every held item ahead of its own again, so an 11-pick round spent 463 s
# picking (2026-12-23). A later pick skips what an earlier one found held; the round's items keep them.
@test "a round's later picks skip the items an earlier pick found held" {
  local h1='{"slug":"held-1","project":"game"}' p1='{"slug":"ok-1","project":"app"}' p2='{"slug":"ok-2","project":"app"}'
  HOST_PROBE=()
  place_host() { return 1; }
  host_free() { echo 9; }
  host_agent() { :; }
  slot_full() { return 1; }
  own_checkout_why() { jq -r .slug <<<"$1" >> "$SANDBOX/read.log"; [ "$(jq -r .project <<<"$1")" != game ] || echo "this machine has no checkout of x"; }
  gate() { :; }
  kick_yields() { return 1; }
  acct_rows() { echo '{}'; }
  start_units() { :; }
  start_item_prep() { r_harness[$2]=claude r_acct[$2]=main r_host[$2]=''; }
  TARGET=4 DRY=0 UNITS_FREE=4
  local items="$h1"$'\n'"$p1"$'\n'"$p2" n=0 room=3 usage=0 gated='' yielded=''
  round_picks || fail "the round failed: $PICK_WHY"
  assert_equal "${#r_it[@]}" 2
  assert_equal "$(grep -c held-1 "$SANDBOX/read.log")" 1
  assert_equal "$items" "$h1"
  # negative control: the pick alone, with nothing skipped, reads the held item each time
  pick_item "$h1"$'\n'"$p2" || fail "no pick: $PICK_WHY"
  assert_equal "$(grep -c held-1 "$SANDBOX/read.log")" 2
}

# ar-11624 review: the pool keeps the item a pick reserved units for, and a pick that fails over a narrowed pool with
# nothing pending reads every item before it parks or stops, so its why names them all.
@test "a round's pool keeps the reserved item, and its last pick reads every item" {
  local u='{"slug":"urgent-1","project":"app","priority":"urgent","weight":"heavy"}' w='{"slug":"w-1","project":"app"}'
  local h1='{"slug":"held-1","project":"game"}' p1='{"slug":"ok-1","project":"app"}' h2='{"slug":"held-2","project":"game"}'
  HOST_PROBE=()
  place_host() { [ "$(jq -r .slug <<<"$1")" = w-1 ] && echo razer-laptop; }
  host_free() { echo 9; }
  host_agent() { :; }
  slot_full() { return 1; }
  runs_now() { [ "$(jq -r '.priority // ""' <<<"$1")" = urgent ]; }
  own_checkout_why() { jq -r .slug <<<"$1" >> "$SANDBOX/read.log"; [ "$(jq -r .project <<<"$1")" != game ] || echo "this machine has no checkout of x"; }
  gate() { :; }
  kick_yields() { return 1; }
  acct_rows() { echo '{}'; }
  start_units() { :; }
  preempt_pick() { return 1; }
  pick_stop() { echo "$PICK_WHY" > "$SANDBOX/stop.why"; }
  # The pick of w-1 (a worker's) keeps the units urgent-1 waits on: the pool after it holds urgent-1, not held-1.
  start_item_prep() { printf '%s\n' "$pool" > "$SANDBOX/pool.$1"; return 1; }
  TARGET=4 DRY=0 UNITS_FREE=1
  local items="$h1"$'\n'"$u"$'\n'"$w" n=0 room=1 usage=0 gated='' yielded=''
  round_picks && fail "the round started something"
  assert_equal "$(jq -r .slug "$SANDBOX/pool.$w")" urgent-1
  # Prep refused ok-1 with nothing pending, and the narrowed pool (held-2) held: the last pick read held-1 again.
  rm -f "$SANDBOX/read.log" "$SANDBOX/stop.why"
  UNITS_FREE=4 items="$h1"$'\n'"$p1"$'\n'"$h2"
  round_picks && fail "the round started something"
  assert_equal "$(jq -r .slug "$SANDBOX/pool.$p1")" held-2
  assert_equal "$(grep -c held-1 "$SANDBOX/read.log")" 2
  run cat "$SANDBOX/stop.why"
  assert_output --partial held-1
  assert_output --partial held-2
}
