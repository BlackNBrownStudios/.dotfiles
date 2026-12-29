#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 182 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'


@test "a pass's own earlier start counts against the load room too" {
  two_items
  echo '27.90 27.90 27.90 1/1 1' > "$DISPATCH_LOADAVG"   # a tenth of a core under the pace: one start fills it
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'wt new' "$NOTES_FIXTURE/calls.log")" 1
  assert_output --partial 'it does not show yet of the 1 started in the last 5 min on'
  assert_output --partial 'the pass stops after 1 started'
}


@test "run publishes NOOP when a gate stops it or no row qualifies" {
  game_ready
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  # A gate stops starts, never the promote: the row is queued and waits, and the case drops it to read an empty board.
  [ -n "$(qitem queued gm-1)" ] || fail "the gated pass did not promote the row"
  rm "$(qitem queued gm-1)"
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  rm -f "$HOME/.local/state/agentctl/fleet-dispatch/last-outcome"
  stub fleet-presence 'echo "away 45 tmux"'
  : > "$NOTES_FIXTURE/rows.game.human"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'no row qualifies'
  assert_equal "$(outcome)" NOOP
}


@test "run publishes BLOCKED when a gate leaves a queue item waiting, the human's dispatch hold included, so its Stopped line and runner row show it" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'queue item fix-game waits'
  assert_equal "$(outcome)" BLOCKED
  stub agent-hold '[ "$2" = dispatch ] || exit 0; echo "held: dispatch since 2026-11-12T09:04:57-0800 by dotfiles: until the queue is set up"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'held (agent-hold dispatch) by dotfiles: until the queue is set up'
  assert_equal "$(outcome)" BLOCKED
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  refute_output --partial 'Dispatch stopped'
  # Age the first blocked pass through the fixed starvation window.
  echo "$(( $(date +%s) - 3600 ))" > "$HOME/.local/state/agentctl/fleet-dispatch/held_since"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_line --index 0 --regexp '^Dispatch stopped 1h[0-9]{2}m: held by dotfiles: until the queue is set up\. Clears with agent-hold release dispatch\.$'
  assert_line 'Dispatch held since 2026-11-12T09:04:57-0800 by dotfiles: until the queue is set up. Clears with agent-hold release dispatch.'
  assert_not_called 'wt new'
}


@test "a dry run publishes nothing, past a gate or at one" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(outcome)" ''
  stub fleet-presence 'echo "here 0 tmux"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(outcome)" ''
}


@test "tier3 gate: a tier-3 row is pulled by the day fill, and its item starts behind the red-fix gate on the account room names" {
  pr_lane_ready
  row agent-runtime agent 'fix it' '- [ ] fix it #tier/3'
  pr_lane_verdict 'fix it' hooks
  acct alt:ok:/acct/alt
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "app-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'CLAUDE_CONFIG_DIR=/acct/alt claude'
  assert_called '/one-shot fix it'
  assert_not_called '--pr-only'
  [ -n "$(qitem running gm-1)" ] || fail "tier3 item not started"
}


@test "a run start logs its model-lane pick and stamps lane_run on the item, at the dispatch floor" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"sonnet\",\"by\":\"rule\",\"model\":\"sonnet\",\"dispatch_model\":\"sonnet\"}" ;; log) echo run-7 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-menu'
  assert_called 'model-lane classify Fix the menu sides --floor sonnet'
  assert_not_called 'model-lane classify Fix the menu sides --floor sonnet --size'
  assert_not_called '--kind'   # a bare row has no kind, and a verdict with no class logs none
  assert_called 'claude --model sonnet'
  assert_called 'model-lane log --item fix-menu --task Fix the menu sides --lane sonnet --by rule --picked sonnet --ran sonnet'
  assert_not_called '--class'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model) $(qfield "$f" lane_run)" 'sonnet run-7'
}


@test "a queue item still waits on every other gate, and a dry run names it and starts nothing" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  # Older than the row the pass promotes: the order reads whole seconds, and a tie goes to the file name (gm-1).
  sed -i "s/^queued: .*/queued: $(date -u -d "-1 hour" +%Y-%m-%dT%H:%M:%SZ)/" "$(qitem queued mine)"
  stub agent-hold '[ "$2" = dispatch ] || exit 0; echo "held: dispatch since 2026-11-12T09:04:57-0800 by binks: load"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'held (agent-hold dispatch) by binks: load, queue item mine waits'
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would start queue item mine: game oneshot high'
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "dry run moved the item"
}
