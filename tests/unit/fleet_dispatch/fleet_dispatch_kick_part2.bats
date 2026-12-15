#!/usr/bin/env bats
# A part of fleet_dispatch_kick.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 165 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'


@test "fleet-dispatch-kick.path watches the wake file, starts the kick runner, and is enabled by default.target.wants" {
  local u="$REPO_ROOT/.config/systemd/user"
  grep -qxF 'PathChanged=%h/.agent/dispatch/.wake' "$u/fleet-dispatch-kick.path"
  grep -qxF 'Unit=agentctl@fleet-dispatch-kick.service' "$u/fleet-dispatch-kick.path"
  [ "$(readlink "$u/default.target.wants/fleet-dispatch-kick.path")" = ../fleet-dispatch-kick.path ] || fail "the .path is not wanted by default.target"
  # The writer and the watcher agree on the file: a wake on a bare HOME lands where the .path looks.
  local h="$BATS_TEST_TMPDIR/wake-home"
  (unset AGENT_STORE_DIR FLEET_DISPATCH_DIR; HOME="$h"; . "$REPO_ROOT/.local/lib/dispatch-wake.sh"; dispatch_wake test)
  [ -f "$h/.agent/dispatch/.wake" ] || fail "dispatch_wake did not write the %h/.agent/dispatch/.wake the .path watches"
}


# systemd drops a wake that lands while the kick runs, so a kick reads the queue again when .wake moved.
# agent-hold is read once a round: the stub writes the wake on the first read only (the write that lands mid-run).
@test "a kick whose wake file moved during its run reads the queue again, once for each move" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the add is a wake of its own
  stub agent-hold "case \"\$*\" in 'check dispatch'*) echo \"\$*\" >> '$SANDBOX/hold.calls'; [ -e '$SANDBOX/hold.done' ] || { : > '$SANDBOX/hold.done'; echo mid-run > '$FLEET_DISPATCH_DIR/.wake'; };; esac; exit 0"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  # Round one starts the item (its start reads the hold again), round two finds the queue empty. The wake landed
  # before round one's queue read, which holds it, so no serve reads it again beside the launch (ar-8458).
  assert_output --partial 'kick: started queue item'
  refute_output --partial 'reading it beside them'
  assert_output --partial 'kick: nothing queued to start'
  assert_equal "$(grep -c 'check dispatch' "$SANDBOX/hold.calls")" 3
  [ -n "$(qitem running mine)" ] || fail "the item did not start"
}


@test "a kick whose wake file did not move reads the queue once, so its own starts never loop it" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the add is a wake of its own
  stub agent-hold "echo \"\$*\" >> '$SANDBOX/hold.calls'; exit 0"   # two reads: the gate, then the start's own
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: started queue item'
  refute_output --partial 'nothing queued'
  assert_equal "$(wc -l < "$SANDBOX/hold.calls")" 2
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "the kick's own start wrote a wake"
}


@test "a kick launches a round's starts at once, and its whole room starts (ar-4935)" {
  five_items
  # Launches 1 to 3 each say so on in.<k> and hold in wt new until go.<k>: in.3 arrives only while all three
  # are in wt new at once, which a launch loop that waits on each start never reaches.
  local k pid
  for k in 1 2 3; do mkfifo "$SANDBOX/in.$k" "$SANDBOX/go.$k"; done
  wt_counted "if [ -p '$SANDBOX/in.'\$k ]; then echo in > '$SANDBOX/in.'\$k; cat '$SANDBOX/go.'\$k >/dev/null; fi; echo \"game-agent-\$k\""
  release() { for k in 1 2 3; do timeout 10 bash -c ': > "$1"' _ "$SANDBOX/go.$k" || true; done; }
  "$REPO_ROOT/.local/bin/fleet-dispatch" kick > "$SANDBOX/kick.out" 2>&1 &
  pid=$!
  for k in 1 2 3; do
    timeout 30 cat "$SANDBOX/in.$k" >/dev/null || { release; wait "$pid"; fail "launch $k never ran beside the others: $(cat "$SANDBOX/kick.out")"; }
  done
  release
  wait "$pid" || fail "the kick failed: $(cat "$SANDBOX/kick.out")"
  run cat "$SANDBOX/kick.out"
  assert_equal "$(grep -c 'started queue item' <<<"$output")" 5
  assert_output --regexp 'kick steps: pr waits [0-9]+s, gates '
  refute_output --partial 'under-used'
  refute_output --partial 'could not start'
  assert_equal "$(running_n)" 5
  assert_equal "$(queued_n)" 0
}


@test "a launch that fails leaves the round's other starts started and gives its units to the next pick (ar-4935)" {
  five_items
  export ACCT_FLEET_CAP=3
  wt_counted 'if [ "$k" = 2 ]; then echo "command too long" >&2; exit 1; fi; echo "game-agent-$k"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'command too long'
  assert_equal "$(grep -c 'kick: could not start queue item' <<<"$output")" 1
  # Three units: the round's two starts and the one the next round picks with the failed launch's unit.
  assert_equal "$(grep -c 'started queue item' <<<"$output")" 3
  assert_equal "$(running_n)" 3
  assert_equal "$(queued_n)" 2
}


@test "a round launches no more than DISPATCH_LAUNCH_FAIL_RUN before one start works, so a broken launch fails that many (ar-4554)" {
  five_items
  wt_counted 'echo "tmux: no server" >&2; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_failure
  assert_equal "$(grep -c 'kick: could not start queue item' <<<"$output")" 3
  assert_equal "$(grep -c '^wt new' "$NOTES_FIXTURE/calls.log")" 3
  assert_equal "$(queued_n)" 5
  # Negative control: launches that work fill the room in the rounds after the first.
  : > "$NOTES_FIXTURE/calls.log"
  wt_counted 'echo "game-agent-$k"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_equal "$(running_n)" 5
}


@test "each pick of a round reads the room with the round's earlier picks pending on their account (ar-4935)" {
  five_items
  acct main:ok
  # The room stub notes how many starts each ask carried as pending.
  mv "$SANDBOX/bin/claude-acct" "$SANDBOX/bin/claude-acct-room"
  stub claude-acct '[ "$1 ${2:-}" != "room --json" ] || grep -c "^claude" <<<"${CLAUDE_ACCT_PENDING:-}" >> "$NOTES_FIXTURE/pending.log"
exec claude-acct-room "$@"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_equal "$(running_n)" 5
  # One round picks all five (launched in waves, start_round_run); each pick's own ask sees the picks before it.
  run sort -u "$NOTES_FIXTURE/pending.log"
  assert_output $'0\n1\n2\n3\n4'
  # One room read per pick, shared by its gate, pick and prep (PICK_ACCT_ROWS, ar-9668): picks 2 to 5 read once each.
  run grep -cx '[1-4]' "$NOTES_FIXTURE/pending.log"
  assert_output 4
}

@test "the picks of a round share one github budget read, a fresh one each round (ar-9444)" {
  five_items
  stub fleet-assess '[ "$1" = --github ] || exit 0; echo x >> "$NOTES_FIXTURE/github.log"; echo "github: 4000/5000 REST calls left, resets 13:00"'
  mkdir "$SANDBOX/share"
  TMPDIR=$SANDBOX/share run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_equal "$(running_n)" 5
  # The pass gate reads it once, then round one gates its picks 2 and 3 and round two its picks 1 and 2: read once
  # a pick, that was five.
  assert_equal "$(wc -l < "$NOTES_FIXTURE/github.log")" 3
  # Each round removes its share when its picks end.
  assert_equal "$(find "$SANDBOX/share" -mindepth 1 -maxdepth 1 -name 'fleet-dispatch-share.*' | wc -l)" 0
}

# ar-8458: a round waited for its slowest launch before cmd_kick saw .wake move, so a close that landed during the
# launches waited the rest of the round and the next round's reads, p50 91 s. Launches 1 to 3 hold in wt new until
# go.1 to go.3 (all three, so a runner slow to start launch 1 cannot let another finish first); the wake lands while they hold, and launch 4 runs (in.4)
# before go.* are written, beside them, not after them.
@test "a wake that lands during a round's launches is read and started beside them, within the room (ar-8458)" {
  five_items
  export ACCT_FLEET_CAP=4
  # One live session leaves room 3, so the round picks 3, all in its first wave (the fail-run cap). The wake comes
  # with that session closed: room 4 beside the 3 launching, so the serve starts one more.
  fleet_state 0; cp "$FLEET_STATE_FILE" "$SANDBOX/state-closed"; fleet_state 1 1
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the adds are wakes of their own
  local pid k
  for k in 1 4; do mkfifo "$SANDBOX/in.$k"; done
  for k in 1 2 3; do mkfifo "$SANDBOX/go.$k"; done
  wt_counted "[ \$k != 1 ] || echo in > '$SANDBOX/in.1'
[ \$k -gt 3 ] || cat \"$SANDBOX/go.\$k\" >/dev/null
[ \$k != 4 ] || timeout 10 sh -c \"echo in > '$SANDBOX/in.4'\" || true   # bounded: a reader that gave up never holds the launch
echo \"game-agent-\$k\""
  release() { for k in 1 2 3; do timeout 10 bash -c ': > "$1"' _ "$SANDBOX/go.$k" || true; done; }
  "$REPO_ROOT/.local/bin/fleet-dispatch" kick > "$SANDBOX/kick.out" 2>&1 &
  pid=$!
  timeout 30 cat "$SANDBOX/in.1" >/dev/null || { release; wait "$pid"; fail "launch 1 never started: $(cat "$SANDBOX/kick.out")"; }
  cp "$SANDBOX/state-closed" "$FLEET_STATE_FILE"
  echo "$(date +%s) item-moved closed-mid-launch" > "$FLEET_DISPATCH_DIR/.wake"
  timeout 30 cat "$SANDBOX/in.4" >/dev/null || { release; wait "$pid"; fail "the wake waited for the round's held launch: $(cat "$SANDBOX/kick.out")"; }
  release
  wait "$pid" || fail "the kick failed: $(cat "$SANDBOX/kick.out")"
  run cat "$SANDBOX/kick.out"
  assert_output --regexp "a wake landed during the round's launches, [0-9]+ still launching or waiting for their wave: reading it beside them \[wake [0-9]+ item-moved closed-mid-launch\]"
  # The serve's start names the wake it served, so stats --kick times it from that wake (kick_lag).
  assert_output --regexp "kick: started queue item [^[]*\[kick [0-9]+\] \[wake [0-9]+ item-moved closed-mid-launch\]"
  # The room holds: the held launch and the finished ones are counted, so the serve starts one, not two.
  assert_equal "$(grep -c 'started queue item' <<<"$output")" 4
  assert_equal "$(running_n)" 4
  assert_equal "$(queued_n)" 1
  # The serve leaves its wake unread; the kick's next round reads it again and notes that read, so the unit's stop
  # starts no kick for it (dispatch_rewake).
  [ "$(cut -d' ' -f2- "$FLEET_DISPATCH_DIR/.wake-read")" = "$(stat -c %y "$FLEET_DISPATCH_DIR/.wake")" ] || fail "no round read the wake the serve left"
  # Negative control: with no wake during the launches, nothing is read beside them.
  for k in 6 7; do agent-queue add --project game --slug "n$k" "next $k" >/dev/null; done
  rm -f "$FLEET_DISPATCH_DIR/.wake"
  wt_counted 'echo "game-agent-$k"'
  export ACCT_FLEET_CAP=7
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  refute_output --partial "during the round's launches"
  assert_equal "$(running_n)" 7
}


# ar-9011: a serve whose pick failed with only its round's launches pending looped in start_items with no pick,
# silent, until a pass waited on the lock: a round's launches phase ran 1396 s on 2026-12-12. Here every item is heavy:
# round one launches 2, which take all 4 units, so the serve beside them has room for sessions but no unit and its pick
# fails. It says why and returns while the launches still hold, and the round finishes once they end.
@test "a serve whose pick fails beside the round's launches says why and returns, so its round finishes (ar-9011)" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=4
  local i k pid
  for i in 1 2 3 4; do agent-queue add --project game --slug "h$i" --weight heavy "heavy $i" >/dev/null; done
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the adds are wakes of their own
  mkfifo "$SANDBOX/in.1"
  for k in 1 2; do mkfifo "$SANDBOX/go.$k"; done
  wt_counted "[ \$k != 1 ] || echo in > '$SANDBOX/in.1'
[ \$k -gt 2 ] || cat \"$SANDBOX/go.\$k\" >/dev/null
echo \"game-agent-\$k\""
  release() { for k in 1 2; do timeout 10 bash -c ': > "$1"' _ "$SANDBOX/go.$k" || true; done; }
  "$REPO_ROOT/.local/bin/fleet-dispatch" kick > "$SANDBOX/kick.out" 2>&1 &
  pid=$!
  timeout 30 cat "$SANDBOX/in.1" >/dev/null || { release; wait "$pid"; fail "launch 1 never started: $(cat "$SANDBOX/kick.out")"; }
  echo "$(date +%s) item-moved closed-mid-launch" > "$FLEET_DISPATCH_DIR/.wake"
  # The serve's line, read as it is written (tail -f), while launches 1 and 2 still hold: a serve that loops never says it.
  timeout 30 grep -m1 -q 'launching, the next round reads it with them done' <(tail --pid="$pid" -n +1 -f "$SANDBOX/kick.out") ||
    { release; kill "$pid" 2>/dev/null; wait "$pid" || :; fail "the serve did not return beside the held launches: $(cat "$SANDBOX/kick.out")"; }
  release
  wait "$pid" || fail "the kick failed: $(cat "$SANDBOX/kick.out")"
  run cat "$SANDBOX/kick.out"
  assert_output --regexp "a wake landed during the round's launches, 2 still launching or waiting for their wave: reading it beside them \[wake [0-9]+ item-moved closed-mid-launch\]"
  assert_output --regexp "kick: run units: h3 \(heavy needs 2 run units, 0 free\).* beside the 2 launching, the next round reads it with them done"
  # Round one's two started, each named once: the serve started none of its own.
  assert_equal "$(grep -c 'kick: started queue item h[12]' <<<"$output")" 2
}


# ar-8909: a launch past its move to running is live in the queue read AND in the serve's LAUNCHING_N, so the serve
# found no room (room 0: '3 launching, 1 of 4 live', PR 5511's fast tier). fresh_starts leaves the launching slugs out.
@test "fresh_starts counts a running item once: one named as launching is left out (ar-8909)" {
  fleet_state 0 1
  local s
  for s in l1 l2 f1; do
    started_item "$s" "lab:$s"
    sed -i "s/^started: .*/started: $(date -u +%Y-%m-%dT%H:%M:%SZ)/" "$(qitem running "$s")"
  done
  run bash -c 'source "$1/.local/src/fleet-dispatch/lib/pass.sh"   # function definitions only
    TOTAL_LIVE=0; fresh_starts; echo "all $TOTAL_LIVE"
    TOTAL_LIVE=0; fresh_starts l1 l2; echo "left $TOTAL_LIVE"' _ "$REPO_ROOT"
  assert_success
  assert_output $'all 3\nleft 1'
}


# ar-6548: on 2026-11-28, 20 closes landed during a kick at its cap, which ended the rounds unread, and the path
# unit dropped their wakes (it stops watching while the kick runs). A moved wake gets a round of its own.
@test "a close that lands during a round gets a round of its own; a pass waiting on the lock or the last round ends them (ar-6548)" {
  five_items
  export ACCT_FLEET_CAP=2   # a round starts the two the room holds, so a second round has none to start
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the adds are wakes of their own
  # The first hold read is a close landing mid-round (agent-queue's wake); the reads after it move nothing.
  stub agent-hold "case \"\$*\" in 'check dispatch'*) [ -e '$SANDBOX/hold.done' ] || { : > '$SANDBOX/hold.done'; echo \"\$(date +%s) item-moved closed-mid-round\" > '$FLEET_DISPATCH_DIR/.wake'; };; esac; exit 0"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'round 2: pr waits '
  refute_output --partial 'round 2: gates'   # the gates are read once a kick (ar-7539)
  assert_output --partial ' item-moved closed-mid-round]'
  refute_output --partial 'round 3: '
  refute_output --partial 'rounds used up'
  assert_equal "$(running_n)" 2
  assert_equal "$(queued_n)" 3
  # Negative control: a pass waiting on the lock ends the rounds, so the kick runs no round 2 and says so; it
  # picks nothing either, leaving the queue to that pass (kick_yields, ar-8430).
  # The kick is the waiting pid here, exec'd under the mark, so the mark names a live fleet-dispatch.
  # The cap leaves room for two more, so it is the waiting pass that ends the kick, not the pace target.
  rm -f "$SANDBOX/hold.done"
  ACCT_FLEET_CAP=4 run bash -c 'echo $$ > "$1/.pass-wait"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_success
  assert_output --partial 'kick: a pass waits on the lock, it starts the queue'
  refute_output --partial 'a wake landed during the round'   # one outcome line a round (ar-6548)
  wake_left_unread   # so the unit's stop starts the next kick, which starts beside the pass (ar-7894, ar-8430)
  refute_output --partial 'round 2: '
  assert_equal "$(running_n)" 2
  rm -f "$FLEET_DISPATCH_DIR/.pass-wait"
  # A wake that moves every round runs out the rounds, and the last line says the next kick reads it.
  stub agent-hold "case \"\$*\" in 'check dispatch'*) echo \"\$(date +%s%N) item-moved again\" > '$FLEET_DISPATCH_DIR/.wake';; esac; exit 0"
  ACCT_FLEET_CAP=4 KICK_ROUNDS=2 run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: rounds used up, a wake landed during its last round (KICK_ROUNDS=2)'
  wake_left_unread   # so the unit's stop starts the next kick for it (ar-7894)
  assert_equal "$(running_n)" 4
  assert_equal "$(queued_n)" 1
}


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
  # The round's first wave launches three (DISPATCH_LAUNCH_FAIL_RUN caps a wave before any start worked).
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


# ar-5747: dispatch_wake_unread read .wake-read with `< file 2>/dev/null`, and bash reports a failed < before a later
# 2> applies, so every pass with no note printed the missing file on stderr. That line read as a missing piece to
# tests/fail-before.sh and voided the base run of #5786's test.
@test "dispatch_wake_unread with no .wake-read note is no unread wake and writes nothing to stderr (ar-5747)" {
  local d="$BATS_TEST_TMPDIR/wake-dir" err="$BATS_TEST_TMPDIR/wake-err" rc=0
  mkdir -p "$d"; echo "1 item-moved first" > "$d/.wake"
  ( . "$REPO_ROOT/.local/lib/dispatch-wake.sh"; dispatch_wake_unread "$d" ) 2>"$err" || rc=$?
  assert_equal "$rc" 1
  [ ! -s "$err" ] || fail "dispatch_wake_unread with no note wrote $(wc -l <"$err") line(s) to stderr"
  # Negative control: a note older than .wake is an unread wake, still silent.
  echo "- 0" > "$d/.wake-read"
  ( . "$REPO_ROOT/.local/lib/dispatch-wake.sh"; dispatch_wake_unread "$d" ) 2>"$err" || fail "a wake past the note read as read"
  [ ! -s "$err" ] || fail "dispatch_wake_unread with a note wrote to stderr"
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
  # and the epoch its kick began, which stats --kick splits the lag at (ar-9151)
  grep -qE "\[kick [0-9]{10}\] \[wake $wake\]" "$log" || fail "the outcome line names no kick begin: $(cat "$log")"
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
