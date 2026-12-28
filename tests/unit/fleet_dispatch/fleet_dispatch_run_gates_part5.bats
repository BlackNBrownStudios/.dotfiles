#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 185 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'


@test "a real pass leaves its headroom for stats; a dry pass, or one older than three passes, gives none" {
  export ACCT_FLEET_CAP=1
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  [ ! -e "$FLEET_DISPATCH_DIR/headroom.json" ] || fail "a dry pass wrote the snapshot"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  # The pass started fix-game and held fix-app on pace (its under-used line), so could_start counts it out though the
  # stub session leaves a slot free (ar-10156); held_by names that hold.
  assert_equal "$(jq -r '[.could_start, .runnable] | @tsv' "$FLEET_DISPATCH_DIR/headroom.json")" $'0\t1'
  assert_equal "$(jq -c '.held_by' "$FLEET_DISPATCH_DIR/headroom.json")" '[{"kind":"pace","cause":"pace","n":1}]'
  run dispatch_stats
  assert_equal "$(jq -r .could_start <<<"$output")" 0
  assert_equal "$(jq -c '[.room_live_runs, .room_max_live, .room_live_hand, .room_held_pace, .room_held_machine, .room_total_live, .room_load_at_hold]' <<<"$output")" '[0,1,0,0,0,0,null]'
  # stats --room is the slot count alone (ar-1737): the same number, with no queue or board read behind it
  run dispatch_stats --room
  assert_equal "$output" '{"room_max_live":1}'
  touch -d '-46 minutes' "$FLEET_DISPATCH_DIR/headroom.json"
  run dispatch_stats
  assert_equal "$(jq -c '[.could_start, .room_max_live]' <<<"$output")" '[null,null]'
  run dispatch_stats --room
  assert_equal "$output" '{}'
  run dispatch_stats --rooms
  assert_failure 2
}


@test "stats --room off the fleet lease holder reads the copy the holder pushed and makes no hop; a stale or missing copy is {} with rc 0 (ar-8965)" {
  stub ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"; exit 255'
  local pushed="$XDG_STATE_HOME/agentctl/dispatch/headroom.json"
  mkdir -p "$FLEET_DISPATCH_DIR" "${pushed%/*}"
  # This machine's own snapshot is its last tenure's: a worker never reads it.
  echo '{"max_live":9}' > "$FLEET_DISPATCH_DIR/headroom.json"
  echo '{"max_live":4}' > "$pushed"
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  assert_output '{"room_max_live":4}'
  touch -d '-46 minutes' "$pushed"
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  assert_output '{}'
  rm -f "$pushed"
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  assert_output '{}'
  assert_not_called 'ssh'
  # Negative control: on the holder --room reads its own snapshot.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  assert_output '{"room_max_live":9}'
}


@test "a pass killed in its headroom read leaves no temp in the synced store; one that ends writes headroom.json alone (ar-10960)" {
  mkdir -p "$SANDBOX/store" "$SANDBOX/scratch"
  write() { run bash -c '. "$1/.local/lib/scratch.sh"; . "$1/.local/src/fleet-dispatch/lib/headroom.sh"
    HEADROOM=$2/store/headroom.json SCRATCH=$2/scratch; headroom_push() { :; }
    headroom_now() { eval "$READ"; }; headroom_write' _ "$REPO_ROOT" "$SANDBOX"; }
  READ='kill -KILL $$' write
  assert_failure 137
  assert_equal "$(ls -A "$SANDBOX/store")" ''
  READ='echo "{\"max_live\":4}"' write
  assert_success
  assert_equal "$(ls -A "$SANDBOX/store")" headroom.json
  assert_equal "$(cat "$SANDBOX/store/headroom.json")" '{"max_live":4}'
}


@test "a real pass hands its headroom to fleet_put for each peer; a dry pass hands none (ar-8965)" {
  game_ready
  worker '0.5 16 1 50'
  # The real roster and ssh, with fleet_put alone stubbed: it records the peer, the path and the document it was given.
  cat > "$SANDBOX/fleet-hosts.sh" <<EOF
. '$REPO_ROOT/.local/lib/fleet-hosts.sh'
fleet_put() { { echo "fleet_put \$*"; cat; } > "\$NOTES_FIXTURE/put.\$1"; }
EOF
  export FLEET_HOSTS_LIB="$SANDBOX/fleet-hosts.sh"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  [ -z "$(compgen -G "$NOTES_FIXTURE/put.*")" ] || fail "a dry pass pushed: $(ls "$NOTES_FIXTURE"/put.*)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(compgen -G "$NOTES_FIXTURE/put.*")" "$NOTES_FIXTURE/put.razer-laptop"
  assert_equal "$(head -n 1 "$NOTES_FIXTURE/put.razer-laptop")" 'fleet_put razer-laptop agentctl/dispatch/headroom.json'
  assert_equal "$(tail -n +2 "$NOTES_FIXTURE/put.razer-laptop")" "$(cat "$FLEET_DISPATCH_DIR/headroom.json")"
}


@test "stats --kick joins each kick start to its wake: p95 of wake-to-start, starts that started nothing left out (ar-6878)" {
  local d="$AGENTCTL_STATE_DIR/fleet-dispatch-kick" now i
  mkdir -p "$d"
  now=$(date +%s)
  : > "$d/activity.log"
  # ten starts that waited 10, 20, ... 100 s, a kick that started nothing 500 s after its wake, a start older than the window, a line with no wake
  for i in 1 2 3 4 5 6 7 8 9 10; do
    printf '[%s] outcome=WORKED kick: started queue item q%s [wake %s item-added q%s]\n' \
      "$(date -d "@$(( now - 3600 + i * 10 ))" --iso-8601=seconds)" "$i" "$(( now - 3600 ))" "$i" >> "$d/activity.log"
  done
  printf '[%s] outcome=NOOP kick: at the pace target (5 of 3 live), starting nothing [wake %s item-added x]\n' \
    "$(date -d "@$(( now - 3000 ))" --iso-8601=seconds)" "$(( now - 3500 ))" >> "$d/activity.log"
  printf '[%s] outcome=WORKED kick: started queue item old [wake %s item-added old]\n' \
    "$(date -d "@$(( now - 9 * 86400 ))" --iso-8601=seconds)" "$(( now - 9 * 86400 - 400 ))" >> "$d/activity.log"
  printf '[%s] outcome=WORKED started queue item nowake\n' "$(date -d "@$(( now - 100 ))" --iso-8601=seconds)" >> "$d/activity.log"
  run dispatch_stats --kick 7
  assert_success
  # wakes counts distinct wake epochs in the window; coverage is the whole log's span, so its 9-day-old wake fills 7 days and not 30
  assert_equal "$(jq -c '[.starts, .p50_s, .p95_s, .max_s, .over_60s, .wakes, .full_window]' <<<"$output")" '[10,50,100,100,4,2,true]'
  run dispatch_stats --kick 30
  assert_equal "$(jq -c '[.starts, .full_window]' <<<"$output")" '[11,false]'
  run dispatch_stats --kick 7 7
  assert_failure 2
  run dispatch_stats --kick x
  assert_failure 2
  rm "$d/activity.log"
  run dispatch_stats --kick
  assert_failure 1
}


@test "stats --kick splits a start's lag at its kick's begin: before_kick and in_kick, lines without the field in the totals only (ar-9151)" {
  local d="$AGENTCTL_STATE_DIR/fleet-dispatch-kick" now w k
  mkdir -p "$d"
  now=$(date +%s) w=$(( now - 3600 )) k=$(( now - 3600 + 300 ))
  # a wake 300 s before the kick began and a start 40 s into the kick; a start logged before the field (totals only)
  printf '[%s] outcome=WORKED kick: started queue item q1 [kick %s] [wake %s item-added q1]\n' \
    "$(date -d "@$(( k + 40 ))" --iso-8601=seconds)" "$k" "$w" > "$d/activity.log"
  printf '[%s] outcome=WORKED kick: started queue item q0 [wake %s item-added q0]\n' \
    "$(date -d "@$(( w + 100 ))" --iso-8601=seconds)" "$w" >> "$d/activity.log"
  # a kick line that started nothing carries both fields too, and counts in neither the starts nor the split
  printf '[%s] outcome=NOOP kick: at the pace target (5 of 5 live) [kick %s] [wake %s item-added q3]\n' \
    "$(date -d "@$(( k + 5 ))" --iso-8601=seconds)" "$k" "$w" >> "$d/activity.log"
  run dispatch_stats --kick 7
  assert_success
  assert_equal "$(jq -c '[.starts, .split_starts, .before_kick.p50_s, .before_kick.p90_s, .in_kick.p50_s, .in_kick.p90_s, .max_s]' <<<"$output")" '[2,1,300,300,40,40,340]'
  # A wake that landed inside the kick (a later round served it) waited for no kick to begin: its lag is all in_kick.
  printf '[%s] outcome=WORKED kick: started queue item q2 [kick %s] [wake %s item-moved q2]\n' \
    "$(date -d "@$(( k + 90 ))" --iso-8601=seconds)" "$k" "$(( k + 60 ))" > "$d/activity.log"
  run dispatch_stats --kick 7
  assert_equal "$(jq -c '[.split_starts, .before_kick.p50_s, .in_kick.p50_s]' <<<"$output")" '[1,0,30]'
}


# 2026-12-11: the lease moved to razer at 07:03 and stats --kick 1 counted razer's 119 starts of the day's 460 (ar-9103).
@test "stats --kick counts every host's kick log, rotated generations included; a peer that does not answer leaves the window short (ar-9103)" {
  local d="$AGENTCTL_STATE_DIR/fleet-dispatch-kick" wh="$SANDBOX/worker-home" now
  now=$(date +%s)
  export FLEET_HOST=state   # the inventory's workstation, whatever this machine is called
  kline() { printf '[%s] outcome=WORKED kick: started queue item %s [wake %s item-added %s]\n' \
    "$(date -d "@$(( now - $1 ))" --iso-8601=seconds)" "$2" "$(( now - $1 - 10 ))" "$2"; }
  mkdir -p "$d" "$wh/.local/lib" "$wh/.local/state/agentctl/fleet-dispatch-kick"
  # this machine holds the lease now: one start in its live log, one older than the day in its rotated one
  kline 100 here > "$d/activity.log"
  kline 200000 here-old | gzip > "$d/activity.log.1.gz"
  # razer held it earlier in the day: a start in its live log and one in each of two rotated generations
  worker '1.0 16 1 50'
  ln -s "$REPO_ROOT/.local/lib/agent-proof.sh" "$wh/.local/lib/agent-proof.sh"
  kline 3000 peer > "$wh/.local/state/agentctl/fleet-dispatch-kick/activity.log"
  kline 6000 peer-rot1 | gzip > "$wh/.local/state/agentctl/fleet-dispatch-kick/activity.log.1.gz"
  kline 9000 peer-rot2 | gzip > "$wh/.local/state/agentctl/fleet-dispatch-kick/activity.log.2.gz"
  # The worker resolves its own state dir from its own HOME, as a real one does.
  stub ssh "[ ! -e '$SANDBOX/ssh.rc' ] || exit \"\$(cat '$SANDBOX/ssh.rc')\"; eval \"set -- \${*: -1}\"; HOME='$wh' AGENTCTL_STATE_DIR= \"\$@\""
  run dispatch_stats --kick 1
  assert_success
  assert_equal "$(jq -c '[.starts, .hosts["razer-laptop"], .unread, .full_window]' <<<"$output")" '[4,3,[],true]'
  assert_equal "$(jq -r '.hosts.state' <<<"$output")" 1
  # Negative control: razer does not answer, so its starts are missing and the window is not called full. With no
  # rotated generation here the read must not fall back to stdin (a bare cat over an empty glob reads it).
  echo 255 > "$SANDBOX/ssh.rc"
  rm "$d/activity.log.1.gz"
  run dispatch_stats --kick 1 < <(kline 500 stdin-a; kline 600 stdin-b)
  assert_success
  assert_equal "$(jq -c '[.starts, .unread, .full_window]' <<<"$output")" '[1,["razer-laptop"],false]'
}


@test "negative control: a fleet worker over its own load pace gets no session, and the pass says why" {
  game_ready
  worker '64.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'over the'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "fix-menu left the queue"
}


# Plan vast-soaring-prism P3: the canary floor that started canaries past a full pace target is gone;
# a canary is a cleanup-class item (classes.json) and starts in queue order like any other.
@test "canary: a fleet past its pace target starts no canary; with room it starts in queue order, on no floor" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6
  fleet_state 8
  agent-queue add --project game --slug ca1 --priority high --from canary --tags canary "check(canary): a 2026w47" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'wt new'
  [ -n "$(qitem queued ca1)" ] || fail "ca1 left the queue past a full target"
  # Positive control: with room, the same canary starts as a plain queue item.
  fleet_state 5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item ca1'
  refute_output --partial 'canary floor'
}


# 2026-11-18: the weekly retro filed 149 canaries at once, and the queue counts every one of them (ar-3029).
@test "canary top-up: a pass queues the canaries DISPATCH_CANARY_KEEP lacks as dispatch's pull; a met keep, a held dispatch and a dry run ask for none" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6
  fleet_state 8
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: 2 queued for 2026w47'"
  agent-queue add --project game --slug ca1 --priority high --from canary --tags canary "check(canary): a 2026w47" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 4'
  assert_output --partial 'canary top-up (keep 5, 1 queued, 4 wanted): canary: 2 queued for 2026w47'
  # Negative controls: a keep met by queued items, a held dispatch and a dry run ask for nothing.
  rm "$SANDBOX/bench.calls"
  agent-queue add --project game --slug ca2 --priority high --from canary --tags canary "check(canary): b 2026w47" >/dev/null
  agent-queue add --project game --slug ca3 --priority high --from canary --tags canary "check(canary): c 2026w47" >/dev/null
  agent-queue add --project game --slug ca4 --priority high --from canary --tags canary "check(canary): d 2026w47" >/dev/null
  agent-queue add --project game --slug ca5 --priority high --from canary --tags canary "check(canary): e 2026w47" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  # A met keep asks only for an earlier week's to be retired (ar-11649); the stub retires none, so it queues none.
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary retire'
  rm "$SANDBOX/bench.calls"
  agent-queue move ca3 done --status ok >/dev/null
  stub agent-hold '[ "$2" = dispatch ] && exit 1; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ ! -e "$SANDBOX/bench.calls" ] || fail "a held dispatch asked: $(cat "$SANDBOX/bench.calls")"
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  [ ! -e "$SANDBOX/bench.calls" ] || fail "a dry run asked: $(cat "$SANDBOX/bench.calls")"
  # Positive control: the same pass with dispatch free and no dry run asks for the one missing.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 1'
}
