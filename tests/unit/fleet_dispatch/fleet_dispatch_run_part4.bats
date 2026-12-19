#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 152 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'run'


# Plan fleet-product-work-first P4: at 14:03 on 2026-11-23 the queue held 34 Unity items and no trader
# one, so no floor could start trader work; the project class's min_live now reads the board for its rows.
@test "run over DISPATCH_LOW_WATER still tops a project class under its min_live up from the board, its project's rows only, counting its items of any class" {
  export ACCT_FLEET_CAP=1
  export DISPATCH_LOW_WATER=2
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row game human 'new map' "- [ ] feat(game): a new map #high $T"
  row app human 'crash' "- [ ] fix(app): crash on load #high $T"
  verdict game human 'new map' dispatch S 1 maps
  verdict app human 'crash' dispatch S 1 crash
  for s in a1 a2 a3 a4 a5 a6; do agent-queue add --project app --slug "$s" "$s"; done
  # Negative control: a game class with no minimum reads no board above the low water.
  class_floors 0 0 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'under its min_live'
  assert_not_called 'judge called'
  [ -z "$(grep -l 'a new map' "$AGENT_QUEUE_DIR"/queued/*.md 2>/dev/null)" ] || fail "min_live 0 read the board"
  # A game item of another class (requested) counts toward the game floor, so a minimum of 1 is met.
  agent-queue add --project game --slug g1 --tags requested "g1"
  class_floors 0 0 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'game is 1 under its min_live'
  [ -z "$(grep -l 'a new map' "$AGENT_QUEUE_DIR"/queued/*.md 2>/dev/null)" ] || fail "the floor read the board with the game minimum met"
  # Under it: the pass above started g1 in a sandbox session that does not live on, so this pass's
  # reap fails it and the game class counts 0 of 2. The floor promotes the game row and not the app one.
  class_floors 0 0 2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'failed queue item g1'
  assert_output --partial 'game is 2 under its min_live, topping game rows up from the board'
  f=$(grep -l 'a new map' "$AGENT_QUEUE_DIR"/queued/*.md 2>/dev/null)
  [ -n "$f" ] || fail "the project floor did not promote the game row: $(ls "$AGENT_QUEUE_DIR"/*/)"
  assert_equal "$(qfield "$f" project)" game
  [ -z "$(grep -l 'crash on load' "$AGENT_QUEUE_DIR"/queued/*.md 2>/dev/null)" ] || fail "the game floor promoted an app row"
}


# floor_short -- the floor-short chain events this test wrote, one per line.
floor_short() { grep -- '--action floor-short' "$NOTES_FIXTURE/calls.log" 2>/dev/null || true; }

@test "run: a project floor that promotes nothing says, with counts, why its project's open rows could not fill it, as one floor-short chain event" {
  export DISPATCH_LOW_WATER=2
  project game beta "$SANDBOX/repos/game"
  row game human 'big a' "- [ ] feat(game): big a #high #size/l $T"
  row game human 'big b' "- [ ] feat(game): big b #high #size/l $T"
  verdict game human 'big a' dispatch L 1 maps
  verdict game human 'big b' dispatch L 1 crash
  class_floors 0 0 2
  "$REPO_ROOT/.local/bin/fleet-dispatch" suggest --write
  # NEGATIVE CONTROL: a dry run says the shortfall and writes no event.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'game still 2 under its min_live'
  [ -z "$(floor_short)" ] || fail "a dry run wrote a floor-short event: $(floor_short)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'game still 2 under its min_live, this fill promoted 0 for its class: 2 open rows \(last pass\): .*2 size/l'
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*.md 2>/dev/null)" ] || fail "an L row was promoted"
  # The line reaches the chain record (log.md is gone): one dispatch event from the project, its text the line said.
  run floor_short
  assert_line --index 0 --regexp '^notes ingest record --stage dispatch --action floor-short --from game --by fleet-dispatch -- game still 2 under its min_live, this fill promoted 0 for its class: 2 open rows'
  [ "${#lines[@]}" -eq 1 ] || fail "expected one floor-short event, got: $output"
  # The same shortfall on the next pass says its line and writes no second event (once per change, as skipped events).
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'game still 2 under its min_live'
  [ "$(floor_short | grep -c .)" -eq 1 ] || fail "a repeat pass wrote another floor-short event: $(floor_short)"
  # A new short count writes a new event. (A min_live 0 pass is no way to fill the floor here: its low-water fill
  # promotes both rows, which then fill it.)
  class_floors 0 0 3
  "$REPO_ROOT/.local/bin/fleet-dispatch" run >/dev/null
  run floor_short
  assert_line --index 1 --partial '--from game --by fleet-dispatch -- game still 3 under its min_live'
  [ "${#lines[@]}" -eq 2 ] || fail "expected two floor-short events, got: $output"
  # A fill that leaves game off the short list drops its stamp, so its next shortfall writes again.
  DRY=0 floor_shorts_keep "other"
  ! grep -q '^game' "$FLOOR_SHORTS" || fail "the game stamp outlived its floor: $(cat "$FLOOR_SHORTS")"
  DRY=0 floor_short_event game 3 'game still 3 under its min_live'
  [ "$(floor_short | grep -c .)" -eq 3 ] || fail "a shortfall after its stamp went wrote no event: $(floor_short)"
}


@test "run: a project floor its rows fill says nothing about a shortfall" {
  export DISPATCH_LOW_WATER=2
  project game beta "$SANDBOX/repos/game"
  row game human 'new map' "- [ ] feat(game): a new map #high $T"
  verdict game human 'new map' dispatch S 1 maps
  class_floors 0 0 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'under its min_live, this fill promoted'
  [ -z "$(floor_short)" ] || fail "a filled floor wrote a floor-short event: $(floor_short)"
}


@test "fill_brought: a project floor counts as committed rows, so a pass they alone brought starts nothing new unless the fill promoted some" {
  run -1 fill_brought "project:game gated" 0
  run -1 fill_brought "gated" 0
  run -0 fill_brought "project:game gated" 1
  run -0 fill_brought "requested project:game gated" 0
  run -0 fill_brought "" 0
}


@test "run with the cleanup class at its min_live does not read the board, so a fresh cleanup row waits" {
  export ACCT_FLEET_CAP=1
  export DISPATCH_CLEANUP_PROJECTS=game DISPATCH_LOW_WATER=1
  class_floors 0 2
  project game beta "$SANDBOX/repos/game"
  row game human 'crash' "- [ ] fix(game): crash on load $T"
  verdict game human 'crash' dispatch S 1 crash
  agent-queue add --project game --slug c1 --tags cleanup "c1"
  agent-queue add --project game --slug c2 --tags cleanup "c2"
  agent-queue add --project game --slug c3 --tags cleanup "c3"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  # the pass starts c1, which leaves 2 runnable cleanup items: the minimum of 2 is met (low water is 1, so only the floor decides)
  assert_output --partial 'started game-agent-1: game: c1'
  refute_output --partial "under its min_live"
  assert_not_called "judge called"
  [ -z "$(qitem queued gm-1)" ] || fail "the floor read the board with the cleanup class at its minimum"
  # negative control: with the minimum at 3 the next pass starts c2, leaves 1 runnable cleanup item, and promotes the same row
  class_floors 0 3
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'cleanup is 2 under its min_live'
  [ -n "$(qitem queued gm-1)" ] || fail "under the floor the cleanup row was not promoted"
}


@test "run --dry-run names every item a pass would start" {
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would start queue item fix-game: game oneshot high'
  assert_output --partial 'would start queue item fix-app: app oneshot low'
  assert_not_called 'wt new'
}

