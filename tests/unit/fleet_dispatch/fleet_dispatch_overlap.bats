#!/usr/bin/env bats
# fleet-dispatch's overlap skip (ar-7421): a queued item that records `overlaps: <slug>` (agent-queue add_overlap,
# tests/integ/agent_queue/agent_queue_overlap.bats) waits a pass while that item is running, waiting or in review
# (pick_item, kind=overlap), and starts once it closes in any way, still queued, never cancelled with it.
# shard-seconds: 37 (measured locally, 2 cases)

load 'common'

# live_and_later -- game's running item `live` (its session alive) and a queued item `later` whose row overlaps it.
live_and_later() {
  project game beta "$SANDBOX/repos/game"
  started_item live lab:game-agent-l1
  printf 'game-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue add --project game --slug later --priority high "the menu again" >/dev/null
  agent-queue set later overlaps=live >/dev/null
}

@test "an item whose row overlaps a running item waits while it runs, and starts once it is cancelled, never cancelled with it" {
  live_and_later
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial "queue item later waits: its row overlaps live's, which is running (agent-queue set later overlaps= clears it)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --regexp 'started [^ ]+: game: later'
  [ -n "$(qitem queued later)" ] || fail "later left the queue while live ran"
  agent-queue move live done --status cancelled >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started [^ ]+: game: later'
}

@test "an urgent or red item whose row overlaps a running item is never skipped; an item with no overlaps: is not either" {
  live_and_later
  agent-queue set later priority=urgent >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  refute_output --partial 'later waits: its row overlaps'
  agent-queue set later priority=high tags=red >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  refute_output --partial 'later waits: its row overlaps'
  # NEGATIVE CONTROL: the same item, cleared, waits on nothing of the kind.
  agent-queue set later tags= overlaps= >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  refute_output --partial 'overlaps'
}
