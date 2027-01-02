#!/usr/bin/env bats
# A start whose `wt new` finds no free worktree slot (exit 75, EX_TEMPFAIL) holds, never fails (ar-9531).

load 'run'


# 2026-12-11 to 13: 331 "no free slot" starts on razer-laptop each counted as a failed launch, and
# DISPATCH_LAUNCH_FAIL_RUN of them in a row ended the pass FAILED. A full slot pool is a wait: the item stays
# queued, the pass starts no more of that repo there, and the next item starts.
@test "a start that finds no free worktree slot stays queued, counts no fail, and the next item starts (ar-9531)" {
  two_items
  agent-queue add --project game --slug fix-game-2 --priority high "fix the game again" >/dev/null
  agent-queue add --project game --slug fix-game-3 --priority high "fix the game a third time" >/dev/null
  stub wt 'case "$PWD" in */game) echo "wt $*" >> "$NOTES_FIXTURE/game.log"; echo "no free slot" >&2; exit 75 ;; esac; echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "app-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'start: fix-game stays queued: no free game slot on '
  assert_output --partial 'queue item fix-game waits for a free worktree slot; it stays queued'
  assert_output --partial 'started queue item fix-app'
  refute_output --partial 'could not start'
  # The game items left waiting make the pass BLOCKED once the fill's round tries them again, never a failed launch.
  [ "$(outcome)" != FAILED ] || fail "the pass ended FAILED"
  for s in fix-game fix-game-2 fix-game-3; do [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"; done
  # NEGATIVE CONTROL: with every item the game's, nothing starts and the pass is BLOCKED on the pool (a runnable
  # item left waiting, queue.sh), never FAILED, though more of them wait than DISPATCH_LAUNCH_FAIL_RUN (3).
  agent-queue add --project game --slug fix-game-4 --priority high "fix the game a fourth time" >/dev/null
  agent-queue move fix-app done --status ok >/dev/null
  : > "$NOTES_FIXTURE/game.log"
  # fix-app's start wrote an ok launch record, which lets a first wave take the whole round (ar-10363); without it
  # the first wave is capped, so the hold between waves (round_slot_hold) is what keeps the fourth off wt new.
  rm -f "${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}/launch-last.local"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'could not start'
  refute_output --partial 'started queue item'
  assert_equal "$(outcome)" BLOCKED
  assert_output --partial 'no free worktree slot for game: '
  assert_output --partial 'no free game worktree slot here'
  # slot is a gate id (gates.tsv), so each held item is a skipped event, not a "not in the list" line.
  refute_output --partial 'is not in'
  # Once one start found the pool full, the pass held the rest of the game items without calling wt new again
  # for each: fewer wt calls than the four game items.
  [ "$(wc -l < "$NOTES_FIXTURE/game.log")" -lt 4 ] || fail "every game item called wt new: $(cat "$NOTES_FIXTURE/game.log")"
  for s in fix-game fix-game-2 fix-game-3 fix-game-4; do [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"; done
  # One game item alone: its own launch finds the pool full, and the pass is BLOCKED the same, never a green NOOP.
  for s in fix-game-2 fix-game-3 fix-game-4; do agent-queue move "$s" done --status ok >/dev/null; done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial '1 queue item(s) this pass picked wait for a free worktree slot'
  assert_equal "$(outcome)" BLOCKED
}


# The same over a placed start: `wt new --host` exits with the worker's wt exit (ssh carries it), so a full
# pool on the worker holds that start, and the pass places no more of that repo on that worker.
@test "a placed start whose worker has no free slot stays queued, counts no fail, and the next item starts (ar-9531)" {
  two_items
  worker '2.0 16 1 50'
  # The worker has an app clone too, so the app item can place there once the game's pool is full.
  printf '            - dest: "%s"\n              repo: app\n' "$SANDBOX/repos/app" >> "$FLEET_INVENTORY"
  # This machine is loaded, so a start places on the worker when it can.
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; case "$*" in *"--host razer-laptop"*"/game"*) echo "no free slot on razer-laptop" >&2; exit 75 ;; esac; echo "app-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'start: fix-game stays queued: no free game slot on razer-laptop'
  assert_output --partial 'queue item fix-game waits for a free worktree slot on razer-laptop; it stays queued'
  assert_output --partial 'started queue item fix-app'
  refute_output --partial 'could not start'
  refute_output --partial 'started queue item fix-game'
  # The loaded machine's pace gate holds what is left (fix-game, BLOCKED), never a failed launch.
  [ "$(outcome)" != FAILED ] || fail "the pass ended FAILED"
  assert_output --partial 'machine pace: fix-game (load'
  # The pass placed no second game start on the worker whose pool it found full.
  run grep -c -- '--host razer-laptop.*/game ' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  [ -n "$(qitem queued fix-game)" ] || fail "the held item left the queue"
}

# 2026-12-30: ar-11759's PR had merged and its close waited, so the start exited 4 (startload.rs MERGED) and the
# round read it as a failed launch: every kick of the day ended FAILED and agentctl@fleet-dispatch-kick.service
# went red (ar-12558). The merged PR is a wait, not a failed launch.
@test "a start whose item's PR merged stays queued, counts no fail, and the kick does not fail (ar-12558)" {
  pr_item MERGED
  stub systemd-run 'exit 0'
  queued_item held high 2026-12-11T14:59:05Z
  agent-queue set held pr=o/game#12 >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  refute_output --partial 'could not start'
  assert_output --partial 'queue item held waits on a PR that lands or closes with no session'
  [ "$(outcome)" != FAILED ] || fail "the kick ended FAILED"
  [ -n "$(qitem queued held)" ] || fail "the merged-PR item left the queue"
}
