#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 149 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_run_gates'


# 2026-12-04: every pass asked for canaries no lane could queue (no source, a spent quota, the week queued), about 20s a pass for nothing (ar-7459).
@test "canary top-up: a top-up that queued nothing is not asked again in its week for DISPATCH_CANARY_IDLE_MIN; a new week or the time passing asks again" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_CANARY_KEEP=3 DISPATCH_CANARY_IDLE_MIN=60
  fleet_state 8
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: codex/sol not queued, no source'"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 3'
  rm "$SANDBOX/bench.calls"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ ! -e "$SANDBOX/bench.calls" ] || fail "an idle top-up asked again within the hour: $(cat "$SANDBOX/bench.calls")"
  # Positive controls: the idle stamp of an earlier week, or one older than the cadence, asks again.
  echo "2000w01 $(date +%s)" > "$FLEET_DISPATCH_DIR/canary-idle"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 3'
  rm "$SANDBOX/bench.calls"
  echo "$(date +%Gw%V) $(( $(date +%s) - 3601 ))" > "$FLEET_DISPATCH_DIR/canary-idle"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 3'
  # A top-up that queued one clears the stamp, so the next pass asks again.
  rm "$SANDBOX/bench.calls"
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: 1 queued for 2026w47'"
  echo "2000w01 0" > "$FLEET_DISPATCH_DIR/canary-idle"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ ! -e "$FLEET_DISPATCH_DIR/canary-idle" ] || fail "a top-up that queued kept the idle stamp"
  # A top-up that failed is not stamped: the next pass asks again.
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: the queue is unreadable, so no lane is topped up'; exit 1"
  # This pass has no stamp to read, and reads none quietly: the open error went to the runner log every pass (ar-10208).
  # Its stderr goes to a file and only its count is shown, so a failure prints no shell error that fail-before.sh reads as structural.
  "$REPO_ROOT/.local/bin/fleet-dispatch" run >/dev/null 2>"$SANDBOX/dispatch.err" || true
  [ ! -e "$FLEET_DISPATCH_DIR/canary-idle" ] || fail "a failed top-up wrote the idle stamp: $(cat "$FLEET_DISPATCH_DIR/canary-idle")"
  n=$(grep -c 'canary-idle' "$SANDBOX/dispatch.err" || true)
  [ "$n" = 0 ] || fail "a pass with no idle stamp logged $n stderr line(s) about reading it"
}


@test "backfill: a #dispatch/backfill project's rows wait while another board has a row that qualifies, and go once none has" {
  backfill_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'would queue: app (beta) human'
  refute_output --partial 'would queue: game'
  assert_output --partial 'backfill: game wait, since other boards have rows that qualify'
  # app's board done: the pass opens the backfill projects and takes game's row
  : > "$NOTES_FIXTURE/rows.app.human"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'backfill: no other board has a row that qualifies, so the backfill projects (game) are read'
  assert_output --partial 'would queue: game (beta) human, fleet, fix crash on load'
  # negative control: with game on, its row goes beside app's (room for both) with no backfill step
  row app human 'fix app crash' "- [ ] fix app crash #high $T"
  DISPATCH_BACKFILL_PROJECTS='' DISPATCH_LOW_WATER=5 run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would queue: game'
  refute_output --partial 'backfill:'
}


@test "backfill: a pass a gate stops never opens the backfill projects, nor does the low-water top-up after it" {
  backfill_ready
  : > "$NOTES_FIXTURE/rows.app.human"
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(outcome)" NOOP
  refute_output --partial 'backfill: no other board'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null)" ] || fail "a gated pass queued a backfill row"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  refute_output --partial 'backfill: no other board'
  refute_output --partial 'would queue: game'
}


@test "backfill: a judge stopped on its budget, with another board's row unjudged, never opens the backfill projects" {
  game_ready
  project app beta "$SANDBOX/repos/app"
  row app human 'fix app crash' "- [ ] fix app crash #high $T"
  export DISPATCH_BACKFILL_PROJECTS=game
  stub judge-stub 'exit 75'
  # A real run: a dry run calls no judge.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'judge stopped at its budget'
  assert_output --partial 'backfill: game wait, since the judge stopped on its budget'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null)" ] || fail "a budget stop queued a backfill row"
}
