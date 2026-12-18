#!/usr/bin/env bats
# fleet-dispatch, a `run` pass: the queue, the board top-up, the pace target and the model-lane and source routing of a start.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.
# One of seven files (fleet_dispatch_run.bats, then _part2 to _part7), split so CI shards can spread them: as one file it was
# a shard by itself (ar-5740, ar-8486). The setup and fixtures all use are in run.bash beside it.

load 'run'


# The two rows that started this: dispatch picked the first on 2026-10-27 under the old,
# untiered policy, and the second was next. Cached verdicts from then must not launch.
@test "run: the 2026-10-27 ci rows, with their old cached dispatch verdicts, start nothing" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'ci: suite.sh retries a batch that dies before any class starts' \
    '- [ ] ci: suite.sh retries a batch that dies before any class starts #high'
  row game agent 'main rebuild drift: buildall moves prefabs, commit a rebuild on main' \
    '- [ ] main rebuild drift: buildall moves prefabs, commit a rebuild on main #high'
  mkdir -p "$FLEET_DISPATCH_DIR"
  for k in 'ci: suite.sh retries a batch that dies before any class starts' \
           'main rebuild drift: buildall moves prefabs, commit a rebuild on main'; do
    jq -cn --arg k "$k" '{project: "game", owner: "agent", key: $k, verdict: "dispatch", size: "S",
      clear: true, agent_only: true}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'no row qualifies'
  assert_not_called 'judge called'
}


@test "run --dry-run names the pick and launches, claims and records nothing" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'would queue: game (beta) human, fleet, fix crash on load, high: fix crash on load'
  assert_not_called 'wt new'
  assert_not_called 'start fix crash'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null)" ] || fail "dry run queued an item"
}


@test "run fills the queue from the board, then starts that item on a detached lab session" {
  game_ready
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'jq:'
  assert_output --partial 'queued game: gm-1'
  assert_output --partial 'started game-agent-1'
  assert_called 'ptask game --exact start -- - [ ] fix crash on load'
  grep -qF -- '- [/] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "row not started"
  f=$(qitem running gm-1)
  [ -n "$f" ] || fail "the promoted item is not running"
  assert_equal "$(qfield "$f" from)" 'board:game:gm-1'
  assert_equal "$(qfield "$f" priority) $(qfield "$f" owner) $(qfield "$f" profile) $(qfield "$f" area)" 'high agent bnb fix crash on load'
  assert_equal "$(qfield "$f" session) $(qfield "$f" origin) $(qfield "$f" model)" 'lab:game-agent-1 run opus'
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game"
  # The session lands through agent-land, which closes the item and its row: the brief names no ptask.
  assert_called 'Merge with agent-land <N> (AGENT_QUEUE_ITEM=gm-1 is set)'
  assert_called 'promoted from the board row "gm-1"'
  assert_called 'The PR body carries the line "Item: gm-1" and the line "Task: gm-1".'
  run grep -c 'ptask game done' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A question blocks one step, and reap, not the session, holds the item on the ask.
  assert_called 'only that step is blocked, not the task'
  assert_called 'once the ask is all that is left, run /wind-down auto'
  assert_called 'If wind-down will not close, end your turn on the question and leave this window open'
  run grep -c 'only when nothing else is left' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run grep -cE 'agent-queue move gm-1 waiting|then stop and leave' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  assert_called 'tmux -L lab set-option -t =game-agent-1: @dispatch game: gm-1'
  [ ! -e "$FLEET_DISPATCH_DIR/live" ] || fail "wrote the retired dispatch/live ledger"
  # The session holds a runner slot on its area, read from the item alone.
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run live_runs
  assert_output 'game/fix crash on load light'
}


# 2026-12-05: a tmux server born of a start keeps every descriptor it inherited; a pass holds .lock and the start lock.
@test "run's wt new, which may start the tmux server, inherits neither the pass lock nor the start lock" {
  game_ready
  stub wt 'for f in /proc/$$/fd/*; do readlink "$f"; done > "$NOTES_FIXTURE/wt.fds"; echo game-agent-1'
  # Negative control: the probe sees a pass lock its caller passes down.
  mkdir -p "$FLEET_DISPATCH_DIR"; exec 9>"$FLEET_DISPATCH_DIR/.lock"
  wt >/dev/null; exec 9>&-
  grep -q '/\.lock$' "$NOTES_FIXTURE/wt.fds" || fail "the fd probe missed an inherited lock: $(cat "$NOTES_FIXTURE/wt.fds")"
  rm "$NOTES_FIXTURE/wt.fds"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1'
  [ -s "$NOTES_FIXTURE/wt.fds" ] || fail "wt new never ran: $output"
  run grep -E '/\.(start\.lock|lock|beside)$' "$NOTES_FIXTURE/wt.fds"
  assert_failure
}


@test "run starts nothing while dispatch is held" {
  game_ready
  stub agent-hold 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'held'
  assert_not_called 'wt new'
}


@test "a run start lands on the account room names, never pick" {
  game_ready
  acct alt:ok:/home/u/.claude-personal
  stub claude-acct '[ "$1" = room ] && { cat "$NOTES_FIXTURE/acct.json"; exit 0; }; echo /wrong/pick'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
  assert_not_called '/wrong/pick'
}


@test "run tops the queue up from the board while fewer than DISPATCH_LOW_WATER items are runnable" {
  export ACCT_FLEET_CAP=1
  game_ready
  row game human 'second row' "- [ ] second row #high $T"
  verdict game human 'second row' dispatch S 1 other
  export DISPATCH_LOW_WATER=3
  agent-queue add --project game --slug mine "mine"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: mine'
  assert_output --partial 'runnable 0 is under the low water 3'
  # Both rows queued to reach the mark; the pass's one start went to the human's item.
  [ -n "$(qitem queued gm-1)" ] && [ -n "$(qitem queued gm-2)" ] || fail "the board did not top the queue up"
  assert_equal "$(grep -c 'wt new' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(outcome)" WORKED
}


@test "run over DISPATCH_LOW_WATER queues an open sprint's dispatchable row before the queue pass, which starts it ahead of queued off-sprint items" {
  export ACCT_FLEET_CAP=1
  export DISPATCH_LOW_WATER=2
  project game beta "$SANDBOX/repos/game"
  row game human gm-9 "- [ ] fix(game): sprint crash #high $T <!-- id:gm-9 -->"
  row game human gm-5 "- [ ] fix(game): off-sprint polish #high $T <!-- id:gm-5 -->"
  verdict game human gm-9 dispatch S 1 crash
  verdict game human gm-5 dispatch S 1 polish
  agent-queue add --project game --slug one --priority low "one"
  agent-queue add --project game --slug two --priority low "two"
  agent-queue add --project game --slug three --priority low "three"
  # Negative control: no open sprint, so the pass starts the queue's first item and reads no board row.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: one'
  [ -z "$(qitem queued gm-9)" ] || fail "a row was queued with no sprint open"
  agent-queue move one done --status cancelled --why test >/dev/null
  rm -f "$NOTES_FIXTURE/calls.log"
  # A done row of the sprint and a queued sprint of the off-sprint row change nothing.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-9", state: "open"}, {id: "gm-8", state: "done"}]},
           {project: "game", queued: true, tasks: [{id: "gm-5", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  # A dry run and a held pass queue no sprint row.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  refute_output --partial 'of the open sprint ahead of the queue pass'
  [ -z "$(qitem queued gm-9)" ] || fail "a dry run queued the sprint row"
  stub agent-hold 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'of the open sprint ahead of the queue pass'
  [ -z "$(qitem queued gm-9)" ] || fail "a held pass queued the sprint row"
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queued 1 dispatchable row(s) of the open sprint ahead of the queue pass'
  assert_output --partial 'started game-agent-1: game: gm-9'
  refute_output --partial 'game: two'
  [ -n "$(qitem running gm-9)" ] || fail "the sprint row did not start: $(ls "$AGENT_QUEUE_DIR"/*/)"
  [[ " $(qfield "$(qitem running gm-9)" tags) " == *" sprint "* ]] || fail "the item has no sprint tag"
  [ -z "$(qitem queued gm-5)" ] || fail "the sprint top-up queued a row off the sprint"
}


@test "run over DISPATCH_LOW_WATER still tops cleanup rows up to the cleanup min_live, as high, and nothing else" {
  export ACCT_FLEET_CAP=1
  export DISPATCH_CLEANUP_PROJECTS=game DISPATCH_LOW_WATER=2
  class_floors 0 2
  project game beta "$SANDBOX/repos/game"
  row game human 'new map' "- [ ] feat(game): a new map #high $T"
  row game human 'crash' "- [ ] fix(game): crash on load #low $T"
  verdict game human 'new map' dispatch S 1 maps
  verdict game human 'crash' dispatch S 1 crash
  agent-queue add --project game --slug one "one"
  agent-queue add --project game --slug two "two"
  agent-queue add --project game --slug three "three"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'cleanup is 2 under its min_live, topping cleanup up from the board'
  f=$(qitem queued gm-1)
  [ -n "$f" ] || fail "the floor did not promote the cleanup row"
  assert_equal "$(qfield "$f" title) | $(qfield "$f" priority) | $(qfield "$f" tags)" 'fix(game): crash on load | high | cleanup tier1'
  [ -z "$(qitem queued gm-2)" ] || fail "the floor promoted a row that is not cleanup"
}


@test "run over DISPATCH_LOW_WATER still tops #requested rows up to the requested min_live, on any project, and nothing else" {
  export ACCT_FLEET_CAP=1
  export DISPATCH_LOW_WATER=2
  class_floors 1 0
  project game beta "$SANDBOX/repos/game"
  row game human 'new map' "- [ ] feat(game): a new map #high $T"
  row game human 'the ask' "- [ ] fix(game): the bench is throwable #requested $T"
  verdict game human 'new map' dispatch S 1 maps
  verdict game human 'the ask' dispatch S 1 bench
  agent-queue add --project game --slug one "one"
  agent-queue add --project game --slug two "two"
  agent-queue add --project game --slug three "three"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'requested is 1 under its min_live, topping requested rows up from the board'
  f=$(qitem queued gm-1)
  [ -n "$f" ] || fail "the floor did not promote the requested row"
  assert_equal "$(qfield "$f" title)" 'fix(game): the bench is throwable'
  [[ " $(qfield "$f" tags) " == *" requested "* ]] || fail "the item lost its requested tag: $(qfield "$f" tags)"
  [ -z "$(qitem queued gm-2)" ] || fail "the floor promoted a row nobody requested"
}


# A command lists the active queue once and shares it, re-reading only after an item write (active_items, ar-10255:
# one run pass listed it 7 times, each read 0.6 to 0.85 s).
@test "active_items: a command answers from one read until an item write, a failed read keeps nothing" {
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review}
  touch -d '2026-01-01' "$AGENT_QUEUE_DIR"/{queued,running,review}   # so the write below moves the stamp whatever the clock's grain
  SCRATCH=$BATS_TEST_TMPDIR/scratch; mkdir -p "$SCRATCH"
  agent-queue() { echo read >>"$BATS_TEST_TMPDIR/reads"; [ ! -e "$BATS_TEST_TMPDIR/down" ] || return 1; echo '{"slug":"a"}'; }
  reads() { wc -l <"$BATS_TEST_TMPDIR/reads"; }
  assert_equal "$(active_items)" '{"slug":"a"}'
  assert_equal "$(active_items)" '{"slug":"a"}'
  assert_equal "$(reads)" 1
  touch "$AGENT_QUEUE_DIR/running/x.md"
  touch "$BATS_TEST_TMPDIR/down"
  run active_items
  assert_failure
  run active_items
  assert_failure
  assert_equal "$(reads)" 3
  rm "$BATS_TEST_TMPDIR/down"
  assert_equal "$(active_items)" '{"slug":"a"}'
  assert_equal "$(reads)" 4
  run ls "$SCRATCH"
  assert_output --regexp '^active\.[0-9.]+$'   # one copy a command, and no part file left
  SCRATCH=''
  active_items >/dev/null
  assert_equal "$(reads)" 5
}

@test "run: a pass that moves no item lists the active queue once" {
  game_ready
  agent-queue add --project game --slug one "one"
  agent-queue() { [ "$*" != 'list --json --state active' ] || echo read >>"$BATS_TEST_TMPDIR/reads"; command agent-queue "$@"; }
  export -f agent-queue
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_equal "$(wc -l <"$BATS_TEST_TMPDIR/reads")" 1
}
