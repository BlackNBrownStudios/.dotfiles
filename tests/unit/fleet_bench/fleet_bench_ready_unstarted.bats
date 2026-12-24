#!/usr/bin/env bats
# fleet-bench, ready_unstarted_h (src/bench/native/chain_run.rs ready_unstarted, src/bench/ready.rs): the hours the oldest ready row has waited while live sat under the pace target, and its RED lines naming the row and the reason dispatch gave.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 6 (estimated at 0.9 s a test plus the chain counts)

load 'common'
bats_require_minimum_version 1.5.0

# ready_fixture: the ar-9862 wait of 2026-12-18 as one project. Rows g-7 and g-8 are ready and g-9 runs; the last dispatch
# pass (5 minutes before T0, the row-state's file time) had 3 live sessions against a target of 10, skipped g-7 for its triage and ranked g-8 out.
# The sightings file, written 10 minutes before T0, first saw g-7 ready 30 hours before T0 and g-8 2 hours before.
ready_fixture() {
  kpi_setup
  export FLEET_DISPATCH_STATE="$SANDBOX/dispatch" BENCH_ROOM_LOG="$SANDBOX/room.jsonl"
  mkdir -p "$FLEET_DISPATCH_STATE" "$FLEET_BENCH_DIR"
  printf 'ready_unstarted_h_max=24\n' >> "$KPI_THRESHOLDS"
  jq -cn '{rows: [{project: "game", key: "g-7", state: "ready"}, {project: "game", key: "g-8", state: "ready"},
    {project: "game", key: "g-9", state: "running"}]}' > "$FLEET_DISPATCH_STATE/row-state.json"
  touch -d "@$((T0 - 300))" "$FLEET_DISPATCH_STATE/row-state.json"
  { jq -cn '{project: "game", key: "g-7", blocked: ["fleet-bench triage queues it"]}'
    jq -cn '{project: "game", key: "g-8", blocked: []}'; } > "$FLEET_DISPATCH_STATE/candidates.jsonl"
  room 3 10
  printf '%s\ngame:g-7\t%s\ngame:g-8\t%s\n' $((T0 - 600)) $((T0 - 108000)) $((T0 - 7200)) > "$FLEET_BENCH_DIR/chain.ready.tsv"
}

# room <live> <target> -> the dispatch pass's room line, 5 minutes before T0
room() {
  jq -cn --arg ts "$(date -d "@$((T0 - 300))" +%FT%T%z)" --argjson l "$1" --argjson g "$2" \
    '{ts: $ts, runnable: 4, room: ($g - $l), live: $l, target: $g, wake: null}' >> "$BENCH_ROOM_LOG"
}

@test "chain: ready_unstarted_h trips past its bound with a RED line naming the oldest ready row and dispatch's reason, and reads 0 once live reaches the target (negative control)" {
  ready_fixture
  run "$SUBJECT" chain --check --kpi ready_unstarted_h
  assert_failure 1
  assert_line 'ready_unstarted_h 30 (max 24)'
  assert_line 'RED ready game:g-7: ready under the target, dispatch: fleet-bench triage queues it'
  refute_line --partial 'g-8'
  refute_line --partial 'g-9'
  # the next pass fills the fleet to its target: no row waits on room, and the sightings start over
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  room 10 10
  run "$SUBJECT" chain --check --kpi ready_unstarted_h
  assert_success
  assert_output ''
  run "$SUBJECT" chain --json --kpi ready_unstarted_h
  run jq -c '.ready_unstarted_h | [.["7d"], .status]' <<<"$output"
  assert_output '[0,"ok"]'
  assert_equal "$(cat "$FLEET_BENCH_DIR/chain.ready.tsv")" "$T0"
}

@test "chain: a ready row dispatch ranked out names that reason once it is the one past the bound" {
  ready_fixture
  printf '%s\ngame:g-8\t%s\n' $((T0 - 600)) $((T0 - 108000)) > "$FLEET_BENCH_DIR/chain.ready.tsv"
  run "$SUBJECT" chain --check --kpi ready_unstarted_h
  assert_failure 1
  assert_line 'RED ready game:g-8: ready under the target, dispatch: eligible but ranked out (area, rank or share)'
}

@test "chain: ready_unstarted_h reads ? when a fresh row-state or room line cannot be read, and --check says it is unreadable" {
  ready_fixture
  rm -f "$FLEET_DISPATCH_STATE/row-state.json"
  run "$SUBJECT" chain --check --kpi ready_unstarted_h
  assert_failure 2
  assert_output --partial 'unreadable: ready_unstarted_h'
  # a row-state no pass rewrote within the orphan gap is a stopped dispatch's last word, not the rows now
  ready_fixture
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  touch -d "@$((T0 - 7200))" "$FLEET_DISPATCH_STATE/row-state.json"
  run "$SUBJECT" chain --check --kpi ready_unstarted_h
  assert_failure 2
  assert_output --partial 'unreadable: ready_unstarted_h'
  # a room line older than the orphan gap says nothing of the room now
  ready_fixture
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts "$BENCH_ROOM_LOG"
  jq -cn --arg ts "$(date -d "@$((T0 - 7200))" +%FT%T%z)" '{ts: $ts, live: 3, target: 10}' > "$BENCH_ROOM_LOG"
  run "$SUBJECT" chain --check --kpi ready_unstarted_h
  assert_failure 2
  assert_output --partial 'unreadable: ready_unstarted_h'
}
