#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so each part fits one shard (ar-8486).

load 'run'


# The model-lane stub runs just before the pass's launch: here it is another start that took the head.
@test "an item another start took between the pick and the launch is not FAILED, and the pass goes on" {
  two_items
  stub model-lane '[ "$1" != trainee ] && [ -n "$(ls "$AGENT_QUEUE_DIR/queued" | grep fix-game)" ] && agent-queue move fix-game running >/dev/null; echo "{}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-game was started by another start'
  assert_output --partial 'started queue item fix-app'
  refute_output --partial 'could not start'
  assert_equal "$(outcome)" WORKED
}


# ar-8533: an item back in the queue while a Claude conversation of its own still runs is not picked (runnable), and
# one that goes live between the pick and the launch is refused there, no failed launch: the pass goes on to the next.
@test "a pass leaves out an item still live in a Claude conversation of its own and starts the next; one live after the pick is no failed launch (ar-8533)" {
  two_items
  agent-queue bump fix-game urgent >/dev/null
  agent-queue claim fix-game --sid conv-idle >/dev/null
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"conv-idle"}' "$$" > "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'fix-game'
  assert_output --partial 'started queue item fix-app'
  assert_equal "$(outcome)" WORKED
  [ -n "$(qitem queued fix-game)" ] || fail "the live item left the queue"
  # Live only after the pick: the model-lane stub runs just before the launch, and writes the conversation's record then.
  # It renames the record into place: a round's launches run side by side, and a `>` from fix-app-2's start truncated
  # the file while fix-game's start read it, which live.rs skips as a file being rewritten (run 52648846944, ar-12183).
  rm "$HOME/.claude/sessions/$$.json"
  agent-queue add --project app --slug fix-app-2 --priority low "fix the app again" >/dev/null
  stub model-lane '[ "$1" = trainee ] || { printf "{\"pid\":%s,\"sessionId\":\"conv-idle\"}" "'"$$"'" > "$HOME/.claude/sessions/tmp.$$" && mv "$HOME/.claude/sessions/tmp.$$" "$HOME/.claude/sessions/'"$$"'.json"; }; echo "{}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'start: fix-game is still live in Claude conversation conv-idle'
  refute_output --partial 'could not start'
  [ -n "$(qitem queued fix-game)" ] || fail "the item refused at its launch left the queue"
}


# ar-8741: runnable leaves out an item whose hold:<resource> is pending, but a pass picks before it launches. A hold
# that went pending in between (hold:ar-8003-landings, 2026-12-09) made the pass FAILED, and fleet-liveness pages on
# a FAILED last-outcome (agentctl liveness). It is a planned wait: the item stays queued and the pass goes on.
@test "an item whose agent-hold goes pending between the pick and the launch waits, and the pass is not FAILED (ar-8741)" {
  # The real agent-hold, in this test's HOME: the sandbox's stub holds nothing.
  stub agent-hold 'exec "'"$REPO_ROOT"'/.local/bin/agent-hold" "$@"'
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  agent-queue add --project game --slug fix-game --priority high --tags hold:ar-8003-landings "fix the game" >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  stub model-lane '[ "$1" = trainee ] || agent-hold claim ar-8003-landings --by landings "land ar-8003" >/dev/null; echo "{}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'start: fix-game waits on hold/ar-8003-landings'
  assert_output --partial 'queue item fix-game waits on its hold'
  assert_output --partial 'started queue item fix-app'
  refute_output --partial 'could not start'
  assert_equal "$(outcome)" WORKED
  [ -n "$(qitem queued fix-game)" ] || fail "the held item left the queue"
  # The held item alone: nothing starts, and the pass is still not FAILED.
  agent-hold release ar-8003-landings --by landings >/dev/null
  agent-queue move fix-app done --status ok >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-game waits on its hold'
  refute_output --partial 'could not start'
  assert_equal "$(outcome)" NOOP
  assert_output --partial '1 queue item(s) this pass picked wait on a hold set after the pick'
  [ -n "$(qitem queued fix-game)" ] || fail "the held item left the queue"
}


# 2026-11-29 (ar-4554): from 00:46 to 03:28 every pass ended on one red item tmux would not take ("command
# too long") and started nothing, with 21 of 26 runnable, and the queued age p90 read 667m.
@test "every failed launch drops its item and the pass starts the next; a pass where every launch fails ends FAILED" {
  two_items
  agent-queue add --project game --slug fix-game-2 --priority high "fix the game again" >/dev/null
  stub wt 'case "$PWD" in */game) echo "command too long" >&2; exit 1 ;; esac; echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "app-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'could not start queue item fix-game (exit 1): command too long'
  assert_output --partial 'could not start queue item fix-game-2 (exit 1): command too long'
  assert_output --partial 'started queue item fix-app'
  assert_equal "$(outcome)" WORKED
  [ -n "$(qitem queued fix-game)" ] || fail "the item that failed to launch left the queue"
  [ -n "$(qitem queued fix-game-2)" ] || fail "the second item that failed to launch left the queue"
  # The negative control: when every launch fails, the pass ends FAILED after DISPATCH_LAUNCH_FAIL_RUN (3) in a row.
  agent-queue add --project game --slug fix-game-3 --priority high "fix the game a third time" >/dev/null
  agent-queue add --project game --slug fix-game-4 --priority high "fix the game a fourth time" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure
  assert_output --partial 'could not start queue item fix-game-2'
  assert_output --partial 'could not start queue item fix-game-3'
  refute_output --partial 'could not start queue item fix-game-4'
  assert_equal "$(outcome)" FAILED
}


@test "a failed launch with every other queue item held still sends the pass on to the board, and its row starts" {
  held_game_app_row
  agent-queue add --project app --slug bad-launch --priority high "launch-bad item" >/dev/null
  stub wt 'case "$WT_NEW_CMD" in *launch-bad*) echo "command too long" >&2; exit 1 ;; esac; echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "app-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'could not start queue item bad-launch (exit 1): command too long'
  assert_output --partial 'cluster for game: fix-game (infra: k3s nodes red'
  assert_output --partial 'queued app: '
  assert_output --partial 'started app-agent-1: app: '
  assert_equal "$(outcome)" WORKED
}


# ar-12284: a pick a hold kept from starting is no start the room read owed, so its line caps to 0 and names the hold.
@test "a pass whose only item another start took publishes NOOP, and its room line caps to 0 held taken (ar-12284)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  two_items
  agent-queue drop fix-app >/dev/null
  stub model-lane '[ "$1" = trainee ] || agent-queue move fix-game running >/dev/null; echo "{}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'another start took the 1 queue item(s) this pass picked'
  assert_equal "$(outcome)" NOOP
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .held]')" '[1,0,"taken"]'
}

# ar-12284: razer picked ar-11699 on every read of 2026-12-29 23:07-23:31 while it was live on the host it last ran on;
# cmd_start refused it (rc 6), the pass said another start took it, and each line owed room 1 with held null.
@test "an item that goes live after the pick is named as live, and its room line caps to 0 held live (ar-12284)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  two_items
  agent-queue drop fix-app >/dev/null
  agent-queue claim fix-game --sid conv-idle >/dev/null
  mkdir -p "$HOME/.claude/sessions"
  stub model-lane '[ "$1" = trainee ] || { printf "{\"pid\":%s,\"sessionId\":\"conv-idle\"}" "'"$$"'" > "$HOME/.claude/sessions/tmp.$$" && mv "$HOME/.claude/sessions/tmp.$$" "$HOME/.claude/sessions/'"$$"'.json"; }; echo "{}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'start: fix-game is still live in Claude conversation conv-idle'
  assert_output --partial '1 queue item(s) this pass picked are still live in a run of their own'
  refute_output --partial 'another start took'
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .held]')" '[1,0,"live"]'
  # NEGATIVE CONTROL: with the conversation gone the same item starts, and its line keeps the room it used
  local k; k=$(wc -l < "$f")
  rm -f "$HOME/.claude/sessions/$$.json"
  stub model-lane 'echo "{}"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-game'
  assert_equal "$(sed -n "$(( k + 1 ))p" "$f" | jq -c '[.runnable, .room, .held]')" '[1,1,null]'
}


@test "run --dry-run names what would stop a real pass and still lists the picks" {
  game_ready
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'load 30.00 on'
  assert_output --partial 'would queue: game'
  assert_not_called 'wt new'
}


@test "run publishes WORKED only for a session it really started" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" WORKED
}


@test "run publishes FAILED when it could not start what it picked" {
  game_ready
  stub wt 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure
  assert_equal "$(outcome)" FAILED
}
