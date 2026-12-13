#!/usr/bin/env bats
# A part of fleet_dispatch_kick.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 60 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'


# ar-8430: a kick's start_items runs rounds until its room is used (798 s on 2026-12-08), and the timed pass that
# waited KICK_WAIT_S on its lock gave up and NOOPed "another pass is running". A kick stops picking once a pass
# waits, so the pass waits one round's launches at most.
@test "a kick stops picking when a pass starts waiting on its lock, after the round it launched (ar-8430)" {
  five_items
  # The first launch marks a pass waiting on the kick, as pass_wait does: the kick's own pid, written before it
  # exec'd, so the mark names a live fleet-dispatch that started before it.
  wt_counted "[ "\$k" != 1 ] || cp '$SANDBOX/kick.pid' '$FLEET_DISPATCH_DIR/.pass-wait'; echo "game-agent-\$k""
  run bash -c 'echo $$ > "$1"; exec "$2" kick' _ "$SANDBOX/kick.pid" "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_success
  # The first round launches the three it picked (DISPATCH_LAUNCH_FAIL_RUN caps a round before any start worked).
  assert_equal "$(grep -c 'started queue item' <<<"$output")" 3
  assert_output --partial 'kick: a pass waits on the lock, the kick stops after 3 started and the pass starts the rest'
  wake_left_unread   # so the unit's stop starts the next kick for the two left (ar-7894)
  assert_equal "$(running_n)" 3
  assert_equal "$(queued_n)" 2
  # Negative control: with no pass waiting the same kick starts the other two.
  rm -f "$FLEET_DISPATCH_DIR/.pass-wait" "$SANDBOX/kick.pid"
  wt_counted 'echo "game-agent-$k"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  refute_output --partial 'a pass waits on the lock'
  assert_equal "$(running_n)" 5
  assert_equal "$(queued_n)" 0
}


# ar-7894: fleet-dispatch-kick.path drops a .wake write that lands while the kick unit is active, so a wake after
# the kick's last check (a pass waiting on the lock, its rounds used up) waited for the next writer or pass: 7
# closes on 2026-12-06. The kick notes what it read; the unit's ExecStopPost (dispatch_rewake) starts it again.
@test "a kick notes the wake it read, and its stop starts the next kick only for a wake it never read (ar-7894)" {
  game_ready
  mkdir -p "$FLEET_DISPATCH_DIR"; echo "1 item-moved first" > "$FLEET_DISPATCH_DIR/.wake"
  # Under INVOCATION_ID a start's wt new runs through systemd-run (no_inherit): never the host's real one.
  stub systemd-run 'while [ "${1#--}" != "$1" ]; do shift; done; exec "$@"'
  INVOCATION_ID=run1 run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial '[wake 1 item-moved first]'
  assert_equal "$(cat "$FLEET_DISPATCH_DIR/.wake-read")" "run1 $(stat -c %y "$FLEET_DISPATCH_DIR/.wake")"
  rewake() { INVOCATION_ID=$1 bash -c '. "$1/.local/lib/dispatch-wake.sh"; dispatch_rewake' _ "$REPO_ROOT"; }
  # Negative control: nothing moved since the read, so the stop starts nothing.
  run rewake run1
  assert_success
  assert_not_called 'agentctl start fleet-dispatch-kick --no-block'
  # A close lands after the read: the stop queues the next kick, without waiting on it.
  touch -d '+1 second' "$FLEET_DISPATCH_DIR/.wake"
  run rewake run1
  assert_success
  assert_output --partial 'dispatch_kick_start: the kick stopped before it read the wake (1 item-moved first); starting a kick'
  assert_called 'agentctl start fleet-dispatch-kick --no-block'
  # Negative controls: a run that read no wake (an ExecCondition skip, a crash) and a run outside systemd never
  # rewake, so a kick that cannot read cannot start itself in a loop.
  : > "$NOTES_FIXTURE/calls.log"
  run rewake run2
  assert_success
  run rewake ''
  assert_success
  assert_not_called 'agentctl start fleet-dispatch-kick --no-block'
}


# ar-7539: a kick cost about a core. Each round asked every worker for its kit and harnesses again (about 3 s a
# worker), and the room's counts read the queue 6 or 7 times and asked each worker session over ssh once per count.
@test "a kick asks each worker for its kit once and its load each round, and its room asks each worker once a round for all its sessions (ar-7539, ar-8066)" {
  game_ready
  worker '2.0 16 1 50'
  remote_item far
  # A second session on the same worker: the room asks tmux about both in one ssh (ar-8066).
  started_item far2 lab:game-agent-2 run
  sed -i 's/^session: .*/&\nhost: razer-laptop/' "$(qitem running far2)"
  printf 'game-agent-1\ngame-agent-2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  fleet_state 1
  rm -f "$FLEET_DISPATCH_DIR/.wake"
  # A wake that moves every round runs both rounds, and each reads the room.
  stub agent-hold "case \"\$*\" in 'check dispatch'*) echo \"\$(date +%s%N) item-moved again\" > '$FLEET_DISPATCH_DIR/.wake';; esac; exit 0"
  KICK_ROUNDS=2 run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'round 2: pr waits '
  # Two probes, one a round, so round 2 reads the load after round 1's starts; only the first asks the kit.
  assert_equal "$(grep '^ssh ' "$NOTES_FIXTURE/calls.log" | grep -c 'FLEET_PROBE_REPOS')" 2
  assert_equal "$(grep '^ssh ' "$NOTES_FIXTURE/calls.log" | grep 'FLEET_PROBE_REPOS' | grep -cF "'kept'")" 1
  # One ssh a round for both sessions: one a session made it 4.
  assert_equal "$(grep '^ssh ' "$NOTES_FIXTURE/calls.log" | grep -c 'has-session')" 2
  grep '^ssh ' "$NOTES_FIXTURE/calls.log" | grep 'has-session' | grep -q 'lab:game-agent-1 lab:game-agent-2' ||
    fail "the room's ssh did not ask about both sessions of razer-laptop"
  # Negative control: a timed pass keeps nothing from a kick, so every probe it makes asks the kit.
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ "$(grep '^ssh ' "$NOTES_FIXTURE/calls.log" | grep -c 'FLEET_PROBE_REPOS')" -ge 1 ]
  assert_equal "$(grep '^ssh ' "$NOTES_FIXTURE/calls.log" | grep 'FLEET_PROBE_REPOS' | grep -cF "'kept'")" 0
}


# The check of ar-6548: a close wakes a kick, and that kick's one outcome line names the close, so the activity
# log joins every close to the kick that read it.
@test "a close moves the wake file, and the kick it wakes logs one outcome line naming it; a kick no wake woke names none (ar-6548)" {
  game_ready
  agent-queue add --project game --slug gone "gone" >/dev/null
  agent-queue add --project game --slug mine "mine" >/dev/null
  rm -f "$FLEET_DISPATCH_DIR/.wake"
  agent-queue move gone done --status failed >/dev/null
  run cat "$FLEET_DISPATCH_DIR/.wake"
  assert_output --regexp '^[0-9]+ item-moved gone$'
  local wake=$output log="$HOME/.local/state/agentctl/fleet-dispatch-kick/activity.log"
  AGENTCTL_NAME=fleet-dispatch-kick run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial "[wake $wake]"
  assert_equal "$(grep -c 'outcome=' "$log")" 1
  grep -q 'outcome=WORKED kick: started queue item mine' "$log" || fail "no start line: $(cat "$log")"
  grep -qF "[wake $wake]" "$log" || fail "the outcome line names no wake: $(cat "$log")"
  [ "$(cat "$FLEET_DISPATCH_DIR/.wake")" = "$wake" ] || fail "the kick's start wrote a wake"
  # Negative control: with no wake file (a kick run by hand) the line names no wake.
  rm -f "$FLEET_DISPATCH_DIR/.wake"
  AGENTCTL_NAME=fleet-dispatch-kick run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: nothing queued to start'
  refute_output --partial '[wake'
  assert_equal "$(grep -c 'outcome=' "$log")" 2
}


# The tier-3 and cleanup regexes are data in classes.json `tier3` (P7 of ar-6688); an empty one would match every row.
@test "tier3 policy: read from classes.json; a registry missing one stops the run with 78; the environment wins" {
  export DISPATCH_CLASSES="$SANDBOX/classes.json"
  unset DISPATCH_T3_SKIP DISPATCH_T3_OBSERVER DISPATCH_CLEANUP_NOT
  echo '{"tier3": {"skip": "\\bsudo\\b", "observer": "#kpi/", "cleanup_not": "\\bdeps\\b"}}' > "$DISPATCH_CLASSES"
  run bash -c 'source "$1/.local/src/fleet-dispatch/lib/core.sh" 2>/dev/null; load_tier3_policy && printf "%s|%s|%s" "$DISPATCH_T3_SKIP" "$DISPATCH_T3_OBSERVER" "$DISPATCH_CLEANUP_NOT"' _ "$REPO_ROOT"
  assert_success
  assert_output '\bsudo\b|#kpi/|\bdeps\b'
  echo '{"tier3": {"skip": "\\bsudo\\b", "observer": "#kpi/"}}' > "$DISPATCH_CLASSES"
  run bash -c 'source "$1/.local/lib/exit-codes.sh"; source "$1/.local/src/fleet-dispatch/lib/core.sh" 2>/dev/null; load_tier3_policy' _ "$REPO_ROOT"
  assert_failure 78
  assert_output --partial "not all set"
  run env DISPATCH_T3_SKIP=a DISPATCH_T3_OBSERVER=b DISPATCH_CLEANUP_NOT=c bash -c 'source "$1/.local/src/fleet-dispatch/lib/core.sh" 2>/dev/null; load_tier3_policy && printf "%s" "$DISPATCH_T3_SKIP"' _ "$REPO_ROOT"
  assert_output a
}
