#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header): the fleet lease, the hosts snapshot, and starts on a worker.

load 'common'
bats_require_minimum_version 1.5.0


# fleet-lease is the sandbox stub, which holds the lease unless FLEET_LEASE_STUB_RC says otherwise; the lease itself is tested in tests/unit/fleet_lease.bats.
OTHER_HOLDS='fleet-lease: fleet-dispatch is a singleton and other holds the fleet lease until 12:00, so state skips it'

@test "the fleet lease: without it run stands down and writes nothing and start, fill and promote refuse; a lease no remote can say is a fault; hosts prints the status" {
  game_ready
  worker '2.0 16 1 50'
  agent-queue add --project game --slug x "x" >/dev/null
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_OUT=$OTHER_HOLDS run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output "fleet-dispatch: run: ${OTHER_HOLDS#fleet-lease: }"
  [ -z "$(outcome)" ] || fail "a stood-down pass published an outcome: $(outcome)"
  FLEET_LEASE_STUB_RC=2 FLEET_LEASE_STUB_OUT='fleet-lease: no remote of the store answered, so state cannot tell who holds the fleet lease and skips fleet-dispatch' \
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure 1
  assert_output --partial 'run: no remote of the store answered'
  local verb
  for verb in start fill promote; do
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_OUT=$OTHER_HOLDS run "$REPO_ROOT/.local/bin/fleet-dispatch" "$verb" --item x
    assert_failure 1
    assert_output "fleet-dispatch: $verb: ${OTHER_HOLDS#fleet-lease: }"
  done
  assert_not_called 'wt new'
  [ -n "$(qitem queued x)" ] || fail "a stood-down verb moved the item"
  [ ! -e "$FLEET_DISPATCH_DIR/headroom.json" ] || fail "a stood-down pass wrote the headroom"
  [ ! -e "$HOME/.local/state/agentctl/dispatch/candidates.jsonl" ] || fail "a stood-down pass wrote the candidates"
  # The negative control: on the holder the same pass runs and writes its headroom and outcome.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -s "$FLEET_DISPATCH_DIR/headroom.json" ] || fail "the holder's pass wrote no headroom"
  [ -n "$(outcome)" ] || fail "the holder's pass published no outcome"
  # hosts leads with the lease, which its --json leaves out.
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


# ar-8793: a pass wrote hosts.json only at its end, so a pass the unit killed at RuntimeMaxSec, or still in its judge,
# wrote none: on 2026-12-10 the bar dropped every worker's slot for an hour while dispatch kept starting work.
@test "a pass writes the hosts snapshot right after its probe, a dead worker's row naming it unreachable; a dry pass writes none" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50 0 1 - 1764640000 1764650000'
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  [ ! -e "$snap" ] || fail "a dry pass wrote the hosts snapshot"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  assert_equal "$(jq -r '.[0].why' "$snap")" 'razer-laptop did not answer over ssh'
  # The write follows the probe (room), ahead of the starts and the judge, so a pass that never reaches its end wrote it.
  local steps; steps=$(grep -o 'pass steps: .*' <<<"$output") || fail "no pass steps line: $output"
  [[ $steps == *", room "*"s, hosts "*"s, "*"rest ("*", judge "* ]] || fail "the hosts snapshot was not written after the probe: $steps"
  # Negative control: no hosts step ahead of the probe.
  [[ $steps != *", hosts "*", room "* ]] || fail "the hosts snapshot was written before the probe: $steps"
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


# done_on <slug> <host> <outcome> [finished] -- a finished item that ran on <host>, in the queue's done/ for today.
done_on() {
  local d="$AGENT_QUEUE_DIR/done/$(date -u +%F)"
  mkdir -p "$d"
  printf 'slug: %s\nproject: game\ntitle: t\nhost: %s\nstatus: ok\noutcome: %s\nfinished: %s\n' \
    "$1" "$2" "$3" "${4:-$(date -u +%FT%TZ)}" > "$d/20261202-000000-$1.md"
}

# ar-7611: the lease holder is in the roster but no worker, so its bar line read live 24 with no cap, free slots or note.
@test "the hosts snapshot carries the lease holder's own row: its run units, free run units, held reason, boot and rate since its tenure" {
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
  assert_equal "$(jq -c '.[1] | [.holder, .max_live, .free, .why]' "$snap")" "$(jq -c '[true, .units_max, ([.slots_free, 0] | max), (.held // "")]' "$hr")"
  jq -e '.[1].boot | type == "number"' "$snap" >/dev/null || fail "the holder's boot is not a number: $(cat "$snap")"
  assert_equal "$(jq -c '.[1].fails' "$snap")" "{\"failed\":2,\"total\":3,\"since\":$ten}"
  assert_equal "$(jq -c '.[0].fails' "$snap")" '{"failed":1,"total":1}'
  # No tenure on record: the holder's rate is null, never the whole window guessed as its own.
  rm "$HOME/.agent/.sync/since-fleet"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(jq -c '.[1].fails' "$snap")" null
}


# ar-7271: 2026-12-01 09:58-17:33 this machine's store sat in a merge conflict while passes placed on razer-laptop,
# whose clone never held those items: 24 read running with no session and 6 slugs got a second active file.
@test "hosts and a hand start refuse a worker while this machine's store has not reached origin; once it has, the same start runs" {
  # The line names the dispatcher's store, not the worker's (ar-7832).
  export FLEET_HOST=disp
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub store-sync-age 'echo "store sync stuck: a merge conflict with origin has stopped every sync since 2026-12-01 09:58"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial "razer-laptop: the dispatcher disp's store has not reached origin (store sync stuck: a merge conflict with origin"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  assert_failure
  assert_output --partial "start: razer-laptop: the dispatcher disp's store has not reached origin"
  assert_output --partial 'fix-menu stays queued'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the refused hand start moved the item: $output"
  # Negative control: once the store is current, the same hand start opens there.
  stub store-sync-age 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  refute_output --partial "has not reached origin"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  assert_success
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
@test "a hand start --host takes the worker's start lock and refuses when another hand start holds it (ar-8162)" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  worker '2.0 16 1 50'
  mkdir -p "$FLEET_DISPATCH_DIR/.start"
  exec 9>"$FLEET_DISPATCH_DIR/.start/host-razer-laptop.lock"
  flock -n 9
  DISPATCH_START_LOCK_WAIT=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --host razer-laptop
  exec 9>&-
  assert_failure
  assert_output --partial 'start: another hand start on razer-laptop held its lock for 1s; fix-menu stays queued'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the refused hand start moved the item: $output"
}
