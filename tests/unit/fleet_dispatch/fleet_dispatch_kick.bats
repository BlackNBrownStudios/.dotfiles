#!/usr/bin/env bats
# fleet-dispatch kick: the fast start-only path an event runs. It starts what is already queued under the
# pass's own gates and room, and does none of the pass's slow work. One of the tests/unit/fleet_dispatch/*.bats
# files; the fixtures and setup they share are in common.bash beside it.

load 'common'
bats_require_minimum_version 1.5.0

@test "kick starts a queued item on a detached session and leaves the pass's own work alone" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'started game-agent-1'
  assert_output --partial 'kick: started queue item'
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game"
  [ -n "$(qitem running mine)" ] || fail "the queued item is not running"
  # No reap, triage, judge or board fill: the board row stays a row, and nothing is published as a pass's outcome.
  assert_not_called 'judge called'
  assert_not_called 'fleet-triage triage'
  [ -z "$(qitem queued gm-1)$(qitem running gm-1)" ] || fail "kick filled the queue from the board"
  [ -z "$(outcome)" ] || fail "kick published an outcome: $(outcome)"
  [ ! -e "$FLEET_DISPATCH_DIR/.kick" ] || fail "kick left its mark on the lock"
}

@test "kick starts no more than the room: DISPATCH_PER_PASS caps it as it caps a pass" {
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  [ -n "$(qitem running fix-game)" ] || fail "the first item did not start"
  [ -n "$(qitem queued fix-app)" ] || fail "kick started past its room"
}

@test "kick over an empty queue starts nothing and promotes no board row" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: nothing queued to start'
  assert_not_called 'wt new'
  assert_not_called 'judge called'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null)" ] || fail "kick promoted a board row"
}

@test "kick stands down while a pass holds the lock, and starts nothing twice" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  mkdir -p "$FLEET_DISPATCH_DIR"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: a pass is in its start phase'
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "kick moved the item while a pass held the lock"
}

@test "kick starts beside a pass outside its start phase, and never beside one whose mark names no live pass (ar-5069)" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  mkdir -p "$FLEET_DISPATCH_DIR"
  # negative control: a mark left by a killed pass names a pid that is no fleet-dispatch (this shell)
  echo "$$" > "$FLEET_DISPATCH_DIR/.beside-open"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: a pass is in its start phase'
  [ -n "$(qitem queued mine)" ] || fail "kick started beside a pass in its start phase"
  # One kick at a time beside a pass: a second stands down while the first holds .beside (ar-5773 /code-review high).
  run flock "$FLEET_DISPATCH_DIR/.beside" flock "$FLEET_DISPATCH_DIR/.lock" bash -c 'echo $$ > "$1/.beside-open"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_success
  assert_output --partial 'kick: another kick is starting beside the pass'
  [ -n "$(qitem queued mine)" ] || fail "a second kick started beside the pass"
  # The next pass waits for a kick still starting beside the last one, and stands down past KICK_WAIT_S.
  KICK_WAIT_S=0 run flock "$FLEET_DISPATCH_DIR/.beside" "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'a kick is still starting beside the last pass'
  [ -n "$(qitem queued mine)" ] || fail "a pass started beside a kick"
  # The holder's mark names a live fleet-dispatch: the kick itself, exec'd under the held lock.
  run flock "$FLEET_DISPATCH_DIR/.lock" bash -c 'echo $$ > "$1/.beside-open"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_success
  assert_output --partial 'kick: started queue item'
  [ -n "$(qitem running mine)" ] || fail "kick did not start beside a pass outside its start phase"
  [ ! -e "$FLEET_DISPATCH_DIR/.kick" ] || fail "a kick that holds no lock left the lock's mark"
}

@test "a kick during a pass's reap and triage starts beside it, and the pass counts that start against its own room (ar-6547)" {
  two_items
  export ACCT_FLEET_CAP=1 REPO_ROOT
  # The pass's triage runs a kick, as a wake during its reap and triage would.
  stub fleet-triage '[ "${1:-}" = triage ] || exit 0
[ -e "$FLEET_DISPATCH_DIR/.beside-open" ] && echo open > "$NOTES_FIXTURE/triage-mark"
"$REPO_ROOT/.local/bin/fleet-dispatch" kick > "$NOTES_FIXTURE/triage-kick" 2>&1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ "$(cat "$NOTES_FIXTURE/triage-mark" 2>/dev/null)" = open ] || fail "the pass did not open the window before its starts"
  run cat "$NOTES_FIXTURE/triage-kick"
  assert_output --partial 'kick: started queue item'
  [ -n "$(qitem running fix-game)" ] || fail "the kick during the pass's triage did not start"
  # The fleet state document predates the kick's start: the pass counts it live, so it starts past no target.
  [ -n "$(qitem queued fix-app)" ] || fail "the pass started past the pace target beside the kick's start"
  [ ! -e "$FLEET_DISPATCH_DIR/.beside-open" ] || fail "the pass left its window open"
}

# ar-7894: a close during a pass's starts woke a kick that stood down ("a pass is in its start phase"), and
# the pass had read its room before the close, so nothing read it until the next writer or pass.
@test "a wake that lands during a pass's starts starts a kick once the pass opens its window again (ar-7894)" {
  two_items
  mkdir -p "$FLEET_DISPATCH_DIR"; echo "1 item-added before" > "$FLEET_DISPATCH_DIR/.wake"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run   # negative control: no wake during the starts
  assert_success
  assert_called 'wt new'
  assert_not_called 'agentctl start fleet-dispatch-kick --no-block'
  agent-queue add --project game --slug fix-more "fix more"
  # The start writes a wake, as a close landing during the pass's starts would.
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; touch -d "+1 second" "$FLEET_DISPATCH_DIR/.wake"; echo "game-agent-1"'
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'wt new'
  assert_output --partial 'dispatch_kick_start: a wake landed while this pass was starting ('   # the words are the reap's close
  assert_called 'agentctl start fleet-dispatch-kick --no-block'
}

@test "a pass whose window a kick still holds past KICK_WAIT_S starts nothing (ar-6547)" {
  two_items
  export KICK_WAIT_S=0
  # The triage stub takes .beside and hands it to a child that lives until the pass ends, as a slow kick would.
  stub fleet-triage '[ "${1:-}" = triage ] || exit 0
exec 9>"$FLEET_DISPATCH_DIR/.beside"; flock 9
tail --pid="$(cat "$FLEET_DISPATCH_DIR/.beside-open")" -f /dev/null >/dev/null 2>&1 3>&- &'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'a kick is still starting beside this pass'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-game)" ] || fail "the pass started while a kick held .beside"
}

# ar-7893: the pass read its room once, at its window's shut, so a close during its starts freed a slot no one read
# until the next pass, while that close's kick stood down as "a pass is in its start phase".
# close_during_starts: two queued items and room for one; the pass's first start closes the one live session
# (the fleet state drops it) and, unless NO_WAKE is set, a wake lands, as that close's would.
close_during_starts() {
  two_items
  export ACCT_FLEET_CAP=2 DISPATCH_PER_PASS=2
  fleet_state 0; cp "$FLEET_STATE_FILE" "$NOTES_FIXTURE/state-closed"
  fleet_state 1 1
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"
if [ ! -e "$NOTES_FIXTURE/closed" ]; then
  : > "$NOTES_FIXTURE/closed"; cp "$NOTES_FIXTURE/state-closed" "$FLEET_STATE_FILE"
  [ -n "${NO_WAKE:-}" ] || echo "1796000000 test: a session closed" > "$FLEET_DISPATCH_DIR/.wake"
fi
case "$*" in *repos/app*) echo app-agent-1 ;; *) echo game-agent-1 ;; esac'
}

@test "a close during a pass's starts gets its slot in the same pass, its own start counted live (ar-7893)" {
  close_during_starts
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'a wake landed during the pass'\''s starts (1796000000 test: a session closed): 1 more fit (1 of 2 live)'
  [ -n "$(qitem running fix-game)" ] || fail "the pass did not start its first item"
  [ -n "$(qitem running fix-app)" ] || fail "the slot the close freed waited for the next pass"
  refute_output --partial 'dispatch_kick_start'   # the re-read noted the wake it served, so the reopen starts no kick
}

@test "a pass reads its room again only when a wake landed during its starts (ar-7893 negative control)" {
  close_during_starts
  NO_WAKE=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -e "$NOTES_FIXTURE/closed" ] || fail "the fixture closed no session during the starts"
  [ -n "$(qitem running fix-game)" ] || fail "the pass did not start its first item"
  [ -n "$(qitem queued fix-app)" ] || fail "the pass read its room again with no wake"
  refute_output --partial 'a wake landed during the pass'\''s starts'
}

@test "a wake re-read keeps to DISPATCH_PER_PASS, and the wake it could not serve gets beside_reopen's kick (ar-7893)" {
  close_during_starts
  DISPATCH_PER_PASS=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -e "$NOTES_FIXTURE/closed" ] || fail "the fixture closed no session during the starts"
  [ -n "$(qitem queued fix-app)" ] || fail "the wake re-read started past DISPATCH_PER_PASS"
  refute_output --partial 'a wake landed during the pass'\''s starts'
  assert_output --partial 'dispatch_kick_start: a wake landed while this pass was starting (1796000000 test: a session closed)'
}

@test "kick at the pace target starts nothing" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  export ACCT_FLEET_CAP=6
  fleet_state 6
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: at the pace target (6 of 6 live), starting nothing'
  assert_not_called 'wt new'
}

# ar-6560: 21 to 23 of 25 sessions live and a close's kick started nothing, logged as "at the pace target". The
# sessions were under the target; the run units were not (a heavy session holds 2), and the line named the wrong bound.
@test "a kick with sessions under the pace target but every run unit held says the run units, not the pace target (ar-6560)" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  started_item big-one lab:lab-big-1 run '' human running
  started_item big-two lab:lab-big-2 run '' human running
  sed -i '/^started:/a weight: heavy' "$AGENT_QUEUE_DIR"/running/*-big-*.md
  [ "$(grep -l '^weight: heavy' "$AGENT_QUEUE_DIR"/running/*-big-*.md | wc -l)" = 2 ] || fail "the fixture items are not heavy"
  printf 'lab-big-1\nlab-big-2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  export ACCT_FLEET_CAP=4
  fleet_state 2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: run units full (4 of 4 held by this runner'\''s sessions, this machine'\''s memory room '
  assert_output --partial '; 2 of 4 sessions live), starting nothing'
  refute_output --partial 'at the pace target'
  assert_not_called 'wt new'
  # Negative control: one unit free and the item starts.
  export ACCT_FLEET_CAP=5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  refute_output --partial 'run units full'
  [ -n "$(qitem running mine)" ] || fail "a free unit under the target did not start the item"
}

@test "kick waits on the dispatch hold and on the load gate, as a pass does" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  stub agent-hold 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: held (agent-hold dispatch)'
  assert_not_called 'wt new'
  stub agent-hold 'exit 0'
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "kick started an item past the load gate"
  # The negative control: with the load down it starts.
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_called 'wt new'
  [ -n "$(qitem running mine)" ] || fail "the item did not start with the gates open"
}

@test "kick on a machine that does not hold the fleet lease stands down and writes nothing" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  local holds='fleet-lease: fleet-dispatch is a singleton and other holds the fleet lease until 12:00, so state skips it'
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_OUT=$holds run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output "fleet-dispatch: kick: ${holds#fleet-lease: }"
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "a stood-down kick moved the item"
  [ ! -e "$FLEET_DISPATCH_DIR/.lock" ] || fail "a stood-down kick took the pass lock"
}

@test "a burst of kicks counts the sessions the last one started, so the stale fleet state does not let them past the pace target" {
  two_items
  export ACCT_FLEET_CAP=6
  fleet_state 5 1   # five live sessions, written a minute ago: a gap of one, whatever starts after
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  [ -n "$(qitem running fix-game)" ] || fail "the first kick did not start"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: at the pace target (6 of 6 live), starting nothing'
  [ -n "$(qitem queued fix-app)" ] || fail "the second kick started past the pace target"
}

# agentctl reads a unit that declares no outcome as STALLED, and a kick must not publish fleet-dispatch's:
# run as its own unit it declares its own (dispatch-event-wake).
@test "a kick run as the fleet-dispatch-kick unit publishes its outcome under that name, never fleet-dispatch's" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  AGENTCTL_NAME=fleet-dispatch-kick run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  [ -s "$HOME/.local/state/agentctl/fleet-dispatch-kick/last-outcome" ] || fail "the kick unit declared no outcome"
  [ -z "$(outcome)" ] || fail "kick published fleet-dispatch's outcome: $(outcome)"
}

# 2026-11-26/27 (ar-4387): kicks started items through a standing hold, and the Stopped line counted on.
@test "a kick that starts an item ends the pass's standing hold without publishing the pass's outcome; one that starts nothing leaves it" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  game_ready
  mkdir -p "$d"; echo "$(( $(date +%s) - 3 * 3600 - 30 ))" > "$d/held_since"; printf 'no account has room; alt is the closest, 4 points over its weekly pace' > "$d/held_why"
  # Negative control: a kick with nothing to start leaves the hold and its duration.
  AGENTCTL_NAME=fleet-dispatch-kick run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_output --partial 'kick: nothing queued to start'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_output --partial 'Dispatch stopped 3h00m: no account has room'
  agent-queue add --project game --slug mine "mine"
  AGENTCTL_NAME=fleet-dispatch-kick run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_output --partial 'kick: started queue item'
  [ ! -e "$d/held_since" ] || fail "a kick's start left the pass's hold standing"
  [ ! -e "$d/held_why" ] || fail "a kick's start left held_why"
  [ -z "$(outcome)" ] || fail "kick published fleet-dispatch's outcome: $(outcome)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
}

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
  # Round one starts the item (its start reads the hold again), the wake is read beside its launch (ar-8458) and
  # left unread, so round two reads it again and finds the queue empty.
  assert_output --partial 'kick: started queue item'
  assert_output --partial "reading it beside them [wake mid-run]"
  assert_output --partial 'kick: nothing queued to start'
  assert_equal "$(grep -c 'check dispatch' "$SANDBOX/hold.calls")" 4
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

# ar-5068: one kick started 5 items in 2 min 37 s, one launch after another, and a timed pass waits KICK_WAIT_S
# (120 s) for a kick's lock; a cap of one start a kick hid it, and the fleet started one session a minute. A round
# launches its picks at once (ar-4935).
five_items() {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  export DISPATCH_PER_PASS=0   # no pass cap: the room is the five units the pace target leaves
  export ACCT_FLEET_CAP=5
  wt_counted 'echo "game-agent-$k"'
  local i
  for i in 1 2 3; do agent-queue add --project game --slug "g$i" "game $i" >/dev/null; done
  for i in 1 2; do agent-queue add --project app --slug "a$i" "app $i" >/dev/null; done
}
queued_n() { find "$AGENT_QUEUE_DIR/queued" -name '*.md' 2>/dev/null | grep -c .; }
running_n() { find "$AGENT_QUEUE_DIR/running" -name '*.md' 2>/dev/null | grep -c .; }
# wt_counted <body>: a wt stub that logs its call and runs <body> with $k, its call's number, counted under a lock
# (launches run at once, so a bare read-and-write of the count would hand two of them one number).
wt_counted() {
  stub wt "k=\$(flock '$SANDBOX/wt.lock' bash -c 'n=\$(( \$(cat \"\$1\" 2>/dev/null || echo 0) + 1 )); echo \$n > \"\$1\"; echo \$n' _ '$SANDBOX/wt.n')
echo \"wt \$*\" >> \"\$NOTES_FIXTURE/calls.log\"
$1"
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
  # Round one picks three (the fail-run cap until a launch works), round two the last two; each pick's own
  # ask sees the picks before it in its round, never one already launched.
  run sort -u "$NOTES_FIXTURE/pending.log"
  assert_output $'0\n1\n2'
}

# ar-8458: a round waited for its slowest launch before cmd_kick saw .wake move, so a close that landed during the
# launches waited the rest of the round and the next round's reads, p50 91 s. Launch 1 holds in wt new until go.1;
# the wake lands while it holds, and launch 4 runs (in.4) before go.1 is written, beside it, not after it.
@test "a wake that lands during a round's launches is read and started beside them, within the room (ar-8458)" {
  five_items
  export ACCT_FLEET_CAP=4   # room 4: round one launches 3 (the fail-run cap), so one more fits beside them
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the adds are wakes of their own
  local pid k
  for k in 1 4; do mkfifo "$SANDBOX/in.$k"; done
  mkfifo "$SANDBOX/go.1"
  wt_counted "if [ \$k = 1 ]; then echo in > '$SANDBOX/in.1'; cat '$SANDBOX/go.1' >/dev/null; fi
[ \$k != 4 ] || timeout 10 sh -c \"echo in > '$SANDBOX/in.4'\" || true   # bounded: a reader that gave up never holds the launch
echo \"game-agent-\$k\""
  release() { timeout 10 bash -c ': > "$1"' _ "$SANDBOX/go.1" || true; }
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
  # The serve noted its read, so the unit's stop starts no kick for it (dispatch_rewake).
  [ "$(cut -d' ' -f2- "$FLEET_DISPATCH_DIR/.wake-read")" = "$(stat -c %y "$FLEET_DISPATCH_DIR/.wake")" ] || fail "the serve left its wake unread"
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

# wake_left_unread: .wake moved after the read .wake-read notes, as an exit line leaves it (ar-7894).
wake_left_unread() {
  [ "$(cut -d' ' -f2- "$FLEET_DISPATCH_DIR/.wake-read")" != "$(stat -c %y "$FLEET_DISPATCH_DIR/.wake")" ] || fail "the exit line noted the wake it left as read"
}

# ar-6548: on 2026-11-28, 20 closes landed during a kick at its cap, which ended the rounds unread, and the path
# unit dropped their wakes (it stops watching while the kick runs). A moved wake gets a round of its own.
@test "a close that lands during a capped round gets a round of its own; a pass waiting on the lock or the last round ends them (ar-6548)" {
  five_items
  rm -f "$FLEET_DISPATCH_DIR/.wake"   # the adds are wakes of their own
  # The first hold read is a close landing mid-round (agent-queue's wake); the reads after it move nothing.
  stub agent-hold "case \"\$*\" in 'check dispatch'*) [ -e '$SANDBOX/hold.done' ] || { : > '$SANDBOX/hold.done'; echo \"\$(date +%s) item-moved closed-mid-round\" > '$FLEET_DISPATCH_DIR/.wake'; };; esac; exit 0"
  DISPATCH_PER_PASS=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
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
  rm -f "$SANDBOX/hold.done"
  DISPATCH_PER_PASS=1 run bash -c 'echo $$ > "$1/.pass-wait"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_success
  assert_output --partial 'kick: a pass waits on the lock, it starts the queue'
  refute_output --partial 'a wake landed during the round'   # one outcome line a round (ar-6548)
  wake_left_unread   # so the unit's stop starts the next kick, which starts beside the pass (ar-7894, ar-8430)
  refute_output --partial 'round 2: '
  assert_equal "$(running_n)" 2
  rm -f "$FLEET_DISPATCH_DIR/.pass-wait"
  # A wake that moves every round runs out the rounds, and the last line says the next kick reads it.
  stub agent-hold "case \"\$*\" in 'check dispatch'*) echo \"\$(date +%s%N) item-moved again\" > '$FLEET_DISPATCH_DIR/.wake';; esac; exit 0"
  DISPATCH_PER_PASS=1 KICK_ROUNDS=2 run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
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
