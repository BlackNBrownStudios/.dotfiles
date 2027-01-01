#!/usr/bin/env bats
# A part of fleet_dispatch_kick.bats (see its header), split so each part fits one shard (ar-8486).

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
# agent-hold is read twice a round (the gate, then the job start's, ar-12166): the stub writes the wake on the first read only (the write that lands mid-run).
@test "a kick whose wake file moved during its run reads the queue again, once for each move" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the add is a wake of its own
  stub agent-hold "case \"\$*\" in 'check dispatch'*) echo \"\$*\" >> '$SANDBOX/hold.calls'; [ -e '$SANDBOX/hold.done' ] || { : > '$SANDBOX/hold.done'; echo mid-run > '$FLEET_DISPATCH_DIR/.wake'; };; esac; exit 0"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  # Round one starts the item (its start reads the hold again), round two finds the queue empty: 2 + 1 + 2 reads. The wake landed
  # before round one's queue read, which holds it, so no serve reads it again beside the launch (ar-8458).
  assert_output --partial 'kick: started queue item'
  refute_output --partial 'reading it beside them'
  assert_output --partial 'kick: nothing queued to start'
  assert_equal "$(grep -c 'check dispatch' "$SANDBOX/hold.calls")" 5
  [ -n "$(qitem running mine)" ] || fail "the item did not start"
}


@test "a kick whose wake file did not move reads the queue once, so its own starts never loop it" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the add is a wake of its own
  stub agent-hold "echo \"\$*\" >> '$SANDBOX/hold.calls'; exit 0"   # three reads: the gate, the job start's (ar-12166), then the start's own
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: started queue item'
  refute_output --partial 'nothing queued'
  assert_equal "$(wc -l < "$SANDBOX/hold.calls")" 3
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
  assert_output --regexp 'kick steps: pr waits [0-9]+s, green reap [0-9]+s, jobs [0-9]+s, gates '
  # ar-10364: the room step names its reads, ";"-separated so the pass log still splits the line at "<digit>s, ".
  assert_output --regexp 'room \(active_items [0-9]+\.[0-9]s; room_sessions [0-9]+\.[0-9]s; live_runs [0-9]+\.[0-9]s; probe_hosts [0-9]+\.[0-9]s; own_room [0-9]+\.[0-9]s; workers_free [0-9]+\.[0-9]s[;)]'
  refute_output --partial 'under-used'
  refute_output --partial 'could not start'
  assert_equal "$(running_n)" 5
  assert_equal "$(queued_n)" 0
}


@test "a launch that fails leaves the round's other starts started and gives its units to the next pick (ar-4935)" {
  five_items
  run_room 3
  memory_moves
  wt_counted 'if [ "$k" = 2 ]; then echo "command too long" >&2; exit 1; fi; memory-moves -1; echo "game-agent-$k"'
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
  local last="$HOME/.local/state/agentctl/dispatch/launch-last.local"
  # broken_kick <wt calls>: a kick whose every launch fails makes that many launches, all failed, and starts none.
  broken_kick() {
    : > "$NOTES_FIXTURE/calls.log"
    wt_counted 'echo "tmux: no server" >&2; exit 1'
    run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
    assert_failure
    assert_equal "$(grep -c 'kick: could not start queue item' <<<"$output")" "$1"
    assert_equal "$(grep -c '^wt new' "$NOTES_FIXTURE/calls.log")" "$1"
    assert_equal "$(queued_n)" 5
  }
  # No launch here to judge by: the first wave caps at 3.
  broken_kick 3
  # The last wave here worked within DISPATCH_LAUNCH_TRUST_S: the first wave is the whole round (ar-10363).
  mkdir -p "${last%/*}"
  echo "ok $(date +%s)" > "$last"
  broken_kick 5
  # That wave failed, so it is noted, and the next kick's first wave caps again.
  assert_equal "$(cut -d' ' -f1 "$last")" fail
  broken_kick 3
  # Another host's ok is no launch here to judge by.
  rm -f "$last"
  echo "ok $(date +%s)" > "${last%.local}.mac-mini"
  broken_kick 3
  # An ok older than the window is no launch to judge by.
  echo "ok $(( $(date +%s) - 21601 ))" > "$last"
  broken_kick 3
  # Negative control: launches that work fill the room in the rounds after the first, and note the wave ok.
  : > "$NOTES_FIXTURE/calls.log"
  wt_counted 'echo "game-agent-$k"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_equal "$(running_n)" 5
  assert_equal "$(cut -d' ' -f1 "$last")" ok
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

# ar-10060: a round's picks read claude-acct's room inputs once (CLAUDE_ACCT_BASE) and each its own verdict over them.
@test "the picks of a round share one room input read (CLAUDE_ACCT_BASE), which the starts step names, and each round reads its own" {
  five_items
  acct main:ok
  # The room stub keeps claude-acct's base contract: a missing base is an input read, written with its seconds.
  mv "$SANDBOX/bin/claude-acct" "$SANDBOX/bin/claude-acct-room"
  stub claude-acct 'if [ "$1 ${2:-}" = "room --json" ]; then
  echo "${CLAUDE_ACCT_BASE:-none}" >> "$NOTES_FIXTURE/base.log"
  [ -z "${CLAUDE_ACCT_BASE:-}" ] || [ -e "$CLAUDE_ACCT_BASE" ] || { : > "$CLAUDE_ACCT_BASE"; echo 0.40 >> "$CLAUDE_ACCT_BASE.reads"; }
fi
exec claude-acct-room "$@"'
  mkdir "$SANDBOX/share"
  TMPDIR=$SANDBOX/share run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_equal "$(running_n)" 5
  # Each round removes its share when its picks end.
  assert_equal "$(find "$SANDBOX/share" -mindepth 1 -maxdepth 1 -name 'fleet-dispatch.*' | wc -l)" 0
  # One round picks all five, each pick reading the room once (ar-9668): five reads over one base, one input read.
  assert_equal "$(grep -cv '^none$' "$NOTES_FIXTURE/base.log")" 5
  assert_equal "$(grep -v '^none$' "$NOTES_FIXTURE/base.log" | sort -u | wc -l)" 1
  assert_output --regexp 'kick steps: .*starts \(5, 1 room input read 0\.40s\) [0-9]+s'
  # Negative control: the base dies with the round, so each round reads its inputs afresh and each label counts its
  # own read: here the round's read adds g5, a wake its serve beside the round's launches picks over a base of its own.
  agent-queue add --project game --slug g4 "game 4" >/dev/null
  stub agent-hold "case \"\$*\" in 'check dispatch'*) [ ! -s '$NOTES_FIXTURE/base.log' ] || [ -e '$SANDBOX/g5.done' ] || { : > '$SANDBOX/g5.done'; agent-queue add --project game --slug g5 'game 5' >/dev/null; };; esac; exit 0"
  : > "$NOTES_FIXTURE/base.log"
  run_room 2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --regexp "kick steps: .*beside the round's launches: starts, 1 room input read 0\.40s [0-9]+s, starts \(2, 1 room input read 0\.40s\) "
  assert_equal "$(grep -v '^none$' "$NOTES_FIXTURE/base.log" | sort -u | wc -l)" 2
}


# review_and_plain: a runnable validate item of app, its author closed ok, and a plain item of game, with room for both.
review_and_plain() {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  run_room 5
  started_item author '' '' '' '' done/2026-11-03 app
  sed -i '/^---$/i status: ok' "$AGENT_QUEUE_DIR"/done/2026-11-03/*-author.md
  agent-queue add --project game --slug plain "plain" >/dev/null
  agent-queue add --project app --slug review --tags validate --after author "validate author" >/dev/null
}

# hold_stub <resource>...: an agent-hold that answers held for those resources alone.
hold_stub() {
  stub agent-hold "case \" $* \" in *\" \$2 \"*) echo \"held: \$2 since 2026-12-28T08:00:00-0800 by agent-1: until the line clears\"; exit 1 ;; esac; exit 0"
}

both_queued() {
  assert_not_called 'wt new'
  [ -n "$(qitem queued review)" ] || fail "$1 let the review start"
  [ -n "$(qitem queued plain)" ] || fail "$1 let the plain item start"
}

# 2026-12-28: #7148's review sat 69 min unstarted behind a dispatch hold set to clear the merge queue.
@test "a validate item starts under the dispatch hold, by a kick, and a plain one waits; a runners hold, a restore walk or load keeps both (ar-13080)" {
  review_and_plain
  hold_stub dispatch runners
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: held (agent-hold dispatch), starting nothing'
  both_queued "a runners hold beside the dispatch hold"
  hold_stub dispatch
  echo activating > "$NOTES_FIXTURE/systemctl.show.fleet-restore.service.ActiveState"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  both_queued "a restore walk"
  rm "$NOTES_FIXTURE/systemctl.show.fleet-restore.service.ActiveState"
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  both_queued "load over the line"
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  # headroom counts the one it may start, and still names the hold.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json --live
  assert_equal "$(jq -r '[.could_start, .runnable, .held_kind] | @tsv' <<<"$output")" $'1\t2\thold'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'the validate items start past the dispatch hold'
  [ -n "$(qitem running review)" ] || fail "the review did not start under the dispatch hold: $output"
  [ -n "$(qitem queued plain)" ] || fail "the plain item started under the dispatch hold"
  # Negative control: released, the plain item starts too.
  hold_stub none
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  [ -n "$(qitem running plain)" ] || fail "the plain item did not start with the hold released: $output"
}


@test "a timed pass starts a validate item under the dispatch hold and leaves a plain one; under a runners hold it starts neither (ar-13080)" {
  review_and_plain
  hold_stub runners
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'paused (held: runners)'
  both_queued "a runners hold"
  hold_stub dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running review)" ] || fail "the review did not start under the dispatch hold: $output"
  [ -n "$(qitem queued plain)" ] || fail "the plain item started under the dispatch hold"
}
