#!/usr/bin/env bats
# fleet-bench, the chain record read off the lease holder (lib/chain.sh ingest_path, holder_ingest): each reader of BENCH_INGEST reads the holder's record, never this machine's partial one (ar-9017).
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash (off_holder).
# shard-seconds: 8 (estimated at 0.9 s a test)

load 'common'
bats_require_minimum_version 1.5.0

@test "holder: wants_unstamped reads the holder's record, unread when the holder does not answer (ar-9017)" {
  chain_fixture
  off_holder
  local day; day=$(date -d "@$((T0 - 86400))" +%F)
  jq -cn --arg d "$day" '
    {ts: "\($d)T10:00:00.1-08:00", lane: "agent", action: "added", from: "game", by: "human", text: "fix(a): one #requested"},
    {ts: "\($d)T10:01:00.1-08:00", lane: "agent", action: "added", from: "game", by: "human", text: "fix(a): two"}' > "$HOLDER_RECORD"
  wants() { "$SUBJECT" chain --json | jq -c '.wants_unstamped["7d"]'; }
  # NEGATIVE CONTROL: this machine holds the lease, so its own record, with no human add, counts none
  this_holds_lease
  run wants
  assert_output 0
  [ ! -e "$SANDBOX/ssh.log" ]
  other_holds_lease
  run wants
  assert_output 0.5
  # the whole record crossed once for the run, however many readers took it
  run grep -c "jsonl' '' *\$" "$SANDBOX/ssh.log"
  assert_output 1
  # one dead holder is asked once for the whole run, not once per reader
  holder_unreachable
  : > "$SANDBOX/ssh.log"
  run wants
  assert_output null
  run grep -c "jsonl' '' *\$" "$SANDBOX/ssh.log"
  assert_output 1
}

@test "holder: a reopen the holder's record holds clears merged_open_rows (row-last), the partial local one does not (ar-9017)" {
  chain_fixture
  printf '%s\n' merged_open_rows_max=0 >> "$KPI_THRESHOLDS"
  off_holder
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}]' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE" > "$DONE.new" && mv "$DONE.new" "$DONE"
  printf '{"ts":"2026-10-27T05:00:00.25-08:00","action":"reopened","from":"game","lane":"agent","id":"g-2"}\n' > "$HOLDER_RECORD"
  this_holds_lease
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'merged_open_rows 1 (max 0)'
  other_holds_lease
  run "$SUBJECT" chain --check
  assert_success
  assert_output ''
  # a holder that does not answer leaves no reopen: the row counts, as with no record
  holder_unreachable
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'merged_open_rows 1 (max 0)'
}

@test "holder: the pipeline's inbox age reads the holder's record (pipeline --ingest, ar-9017)" {
  pipeline_fixture
  off_holder
  # the holder's record saw the first outbox line 2h ago
  jq -cn --arg ts "$(date -d "@$((T0 - 7200))" +%FT%T.123456789%:z)" '{ts: $ts, action: "added", stage: "intake", text: "one"}' > "$HOLDER_RECORD"
  oldest() { "$SUBJECT" pipeline --json | jq -c '.steps[] | select(.step == "inbox") | .oldest_min'; }
  this_holds_lease
  run oldest
  refute_output 120
  other_holds_lease
  run oldest
  assert_output 120
  holder_unreachable
  run oldest
  refute_output 120
}

# churn_holder_fixture: the churn events on the holder only, over the days before T0
churn_holder_fixture() {
  kpi_setup
  off_holder
  day() { date -d "@$((T0 - $1 * 86400))" +%F; }
  ev() { jq -cn --arg a "$1" --arg id "$2" --arg day "$3" '{action: $a, id: $id, from: "agent-runtime", lane: "agent", ts: "\($day)T10:00:00-08:00", by: "s1", origin: "plan"}'; }
  { ev added a1 "$(day 1)"; ev added a2 "$(day 1)"; ev done a1 "$(day 1)"; } > "$HOLDER_RECORD"
}

@test "holder: the churn rows of kpi and churn read the holder's record (kpi-live, churn, ar-9017)" {
  churn_holder_fixture
  filed() { "$SUBJECT" kpi --json | jq -c '.churn_filed_per_closed["7d"]'; }
  # NEGATIVE CONTROL: this machine holds the lease, so its own empty record has no day to count
  this_holds_lease
  run filed
  assert_output null
  other_holds_lease
  run filed
  assert_output 2
  run "$SUBJECT" churn --json
  assert_success
  run jq -sc 'map(.filed) | add' <<<"$output"
  assert_output 2
  holder_unreachable
  run filed
  assert_output null
  run "$SUBJECT" churn --check
  assert_failure 2
  assert_output --partial 'the chain event log cannot be read'
}

@test "holder: inflow attributes a row from the holder's record, and says so when it cannot read it (ar-9017)" {
  chain_fixture
  off_holder
  jq -cn --arg d "$(date -d "@$((T0 - 86400))" +%F)" '{rows: [{profile: "personal", project: "game", lane: "agent", state: "open", id: "g-5001", since: $d, tags: []}]}' > "$BJSON"
  jq -cn --arg d "$(date -d "@$((T0 - 86400))" +%F)" '{action: "added", id: "g-5001", from: "game", lane: "agent", ts: "\($d)T10:00:00-08:00", by: "s1", origin: "plan"}' > "$HOLDER_RECORD"
  sources() { "$SUBJECT" inflow --project game --json | jq -cS '[.sources[] | select(.open > 0) | {(.source): .open}] | add'; }
  this_holds_lease
  run sources
  assert_output '{"unrecorded":1}'
  other_holds_lease
  run sources
  assert_output '{"plan":1}'
  holder_unreachable
  run "$SUBJECT" inflow --project game
  assert_failure 1
  assert_output --partial 'the chain event log cannot be read'
}

@test "holder: landed scores an item's row source from the holder's record (landed_events, ar-9017)" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  export BENCH_DONE_ITEMS_CMD=items-stub
  off_holder
  red_item b done 'feat: a claim' -7200 -3600 o/r#2 sha2 ok night
  jq -c '. + {project: "agent-runtime", type: "feat", row: "agent-runtime:ar-11"}' "$ITEMS" > "$ITEMS.new" && mv "$ITEMS.new" "$ITEMS"
  jq -cn '{ts: "2026-11-20T10:11:00-08:00", action: "added", from: "agent-runtime", lane: "agent", id: "ar-11", by: "c7e6e068", origin: "plan", text: "feat(x): a claim"}' > "$HOLDER_RECORD"
  source_of() { "$SUBJECT" landed --json | jq -r '.rows[0].source'; }
  this_holds_lease
  run source_of
  assert_output unrecorded
  other_holds_lease
  run source_of
  assert_output plan
  holder_unreachable
  run "$SUBJECT" landed
  assert_failure 1
}
