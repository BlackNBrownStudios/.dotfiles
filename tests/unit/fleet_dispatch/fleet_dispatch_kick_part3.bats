#!/usr/bin/env bats
# A part of fleet_dispatch_kick.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 85 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'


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
  # Round one picks three (the fail-run cap until a launch works), round two the last two; each pick's own
  # ask sees the picks before it in its round, never one already launched.
  run sort -u "$NOTES_FIXTURE/pending.log"
  assert_output $'0\n1\n2'
}

# ar-8458: a round waited for its slowest launch before cmd_kick saw .wake move, so a close that landed during the
# launches waited the rest of the round and the next round's reads, p50 91 s. Launches 1 to 3 hold in wt new until
# go.1 to go.3 (all three, so a runner slow to start launch 1 cannot let another finish first); the wake lands while they hold, and launch 4 runs (in.4)
# before go.* are written, beside them, not after them.
@test "a wake that lands during a round's launches is read and started beside them, within the room (ar-8458)" {
  five_items
  export ACCT_FLEET_CAP=4   # room 4: round one launches 3 (the fail-run cap), so one more fits beside them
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
  echo "$(date +%s) item-moved closed-mid-launch" > "$FLEET_DISPATCH_DIR/.wake"
  timeout 30 cat "$SANDBOX/in.4" >/dev/null || { release; wait "$pid"; fail "the wake waited for the round's held launch: $(cat "$SANDBOX/kick.out")"; }
  release
  wait "$pid" || fail "the kick failed: $(cat "$SANDBOX/kick.out")"
  run cat "$SANDBOX/kick.out"
  assert_output --regexp "a wake landed during the round's launches, [0-9]+ still launching: reading it beside them \[wake [0-9]+ item-moved closed-mid-launch\]"
  # The serve's start names the wake it served, so stats --kick times it from that wake (kick_lag).
  assert_output --regexp "kick: started queue item [^[]*\[wake [0-9]+ item-moved closed-mid-launch\]"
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
