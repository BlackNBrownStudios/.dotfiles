#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 152 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'run'


# floor_short -- the floor-short chain events this test wrote, one per line.
floor_short() { grep -- '--action floor-short' "$NOTES_FIXTURE/calls.log" 2>/dev/null || true; }

@test "run: a project class still under its min_live after the fill says, with counts, why its project's open rows could not fill it, as one floor-short chain event" {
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
  # A new short count writes a new event.
  class_floors 0 0 3
  "$REPO_ROOT/.local/bin/fleet-dispatch" run >/dev/null
  run floor_short
  assert_line --index 1 --partial '--from game --by fleet-dispatch -- game still 3 under its min_live'
  [ "${#lines[@]}" -eq 2 ] || fail "expected two floor-short events, got: $output"
  # A fill that leaves game off the short list drops its stamp, so its next shortfall writes again.
  local shorts="${CANDIDATES%/*}/floor-shorts.tsv"
  grep -q '^game' "$shorts" || fail "no game stamp in $shorts"
  class_floors 0 0 0
  "$REPO_ROOT/.local/bin/fleet-dispatch" run >/dev/null
  ! grep -q '^game' "$shorts" || fail "the game stamp outlived its floor: $(cat "$shorts")"
  class_floors 0 0 3
  "$REPO_ROOT/.local/bin/fleet-dispatch" run >/dev/null
  [ "$(floor_short | grep -c .)" -eq 3 ] || fail "a shortfall after its stamp went wrote no event: $(floor_short)"
}


@test "run: a project class its rows fill says nothing about a shortfall" {
  project game beta "$SANDBOX/repos/game"
  row game human 'new map' "- [ ] feat(game): a new map #high $T"
  verdict game human 'new map' dispatch S 1 maps
  class_floors 0 0 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'under its min_live, this fill promoted'
  [ -z "$(floor_short)" ] || fail "a filled floor wrote a floor-short event: $(floor_short)"
}


@test "run --dry-run names every item a pass would start" {
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would start queue item fix-game: game oneshot high'
  assert_output --partial 'would start queue item fix-app: app oneshot low'
  assert_not_called 'wt new'
}

