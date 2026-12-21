#!/usr/bin/env bats
# fleet-bench, the chain record read off the lease holder (lib/chain.sh ingest_path, holder_ingest): each reader of BENCH_INGEST reads the holder's record, never this machine's partial one (ar-9017).
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash. The holder helpers (off_holder) live here: the fail-before check runs a changed file alone on the merge base, so a helper in common.bash would read as missing there.
# shard-seconds: 8 (estimated at 0.9 s a test)

load 'common'
bats_require_minimum_version 1.5.0

# off_holder: another machine ("holder") holds the fleet lease, so a reader of the chain record reads the holder's
# (reads.rs holder_remote, over fleet-host-run). BENCH_INGEST is this machine's own record, under the home as notes keeps it, and empty; the holder's is
# $HOLDER_RECORD, which a test fills. The ssh stub runs the command here, on that file in place of the one the command
# names; ssh.log keeps each call. this_holds_lease and other_holds_lease switch who holds it (the other, from the start).
off_holder() {
  export FLEET_HOST=peer FLEET_INVENTORY="$SANDBOX/inventory.yml" FLEET_LEASE=lease-stub
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        holder:\n          ansible_host: 192.0.2.1\n        peer:\n          ansible_host: 192.0.2.2\n' > "$FLEET_INVENTORY"
  printf '#!/usr/bin/env bash\n[ "$1" = holder ] && cat "%s/holder-name"\n' "$SANDBOX" > "$SANDBOX/bin/lease-stub"
  export BENCH_INGEST="$HOME/.local/state/notes/ingest.jsonl"
  HOLDER_RECORD="$HOME/.local/state/notes/holder-ingest.jsonl"
  mkdir -p "${BENCH_INGEST%/*}"
  : > "$BENCH_INGEST"
  cat > "$SANDBOX/bin/ssh" <<SH
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/ssh.log"
while [ \$# -gt 0 ]; do case "\$1" in -o|-p) shift 2 ;; -*) shift ;; *) break ;; esac; done
shift
c="\$*"
exec bash -c "\${c//ingest.jsonl/holder-ingest.jsonl}"
SH
  chmod +x "$SANDBOX/bin/lease-stub" "$SANDBOX/bin/ssh"
  other_holds_lease
}
this_holds_lease() { echo peer > "$SANDBOX/holder-name"; }
other_holds_lease() { echo holder > "$SANDBOX/holder-name"; }
# holder_unreachable: ssh to the holder fails, as from a worker that cannot reach it
holder_unreachable() { printf '#!/usr/bin/env bash\necho "$*" >> "%s/ssh.log"\nexit 255\n' "$SANDBOX" > "$SANDBOX/bin/ssh"; }

@test "chain: off the lease holder prio_default reads the holder's chain record, never this machine's partial one (ar-8982)" {
  chain_fixture
  printf '%s\n' prio_default_max=0 >> "$KPI_THRESHOLDS"
  off_holder
  jq -c '.rows |= map(. + {priority: "normal", prio_why: "upkeep"}) | .rows += [
    ("d-2", "d-3" | {project: "game", id: ., owner: "agent", state: "open", untriaged: true, since: "2026-11-30", tags: []})]' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  # This machine's own record lacks every worker's lines: no filing event and no pass, so both rows count. The
  # holder's took them in: both were added after the last priority pass started, so neither is one it missed.
  {
    jq -cn '{ts: "2026-11-30T04:30:00Z", action: "tagged", id: "g-1", by: "inbox-triage", why: "+#why/fault +#normal"}'
    jq -cn '("d-2", "d-3") as $id | {ts: "2026-11-30T05:00:00Z", action: "added", id: $id, by: "s1", origin: "agent-queue"}'
  } > "$HOLDER_RECORD"
  # NEGATIVE CONTROL: this machine holds the lease, so it reads its own record, both rows in it
  this_holds_lease
  TZ=UTC run "$SUBJECT" prio-defaults
  assert_success
  assert_line 'prio_default 2'
  [ ! -e "$SANDBOX/ssh.log" ]
  # another machine holds it: the holder's record, read over ssh, places both after the pass
  other_holds_lease
  TZ=UTC run "$SUBJECT" prio-defaults
  assert_success
  assert_output 'prio_default 0'
  run grep -c 192.0.2.1 "$SANDBOX/ssh.log"
  assert_output 1
  run grep -cF "$HOME/" "$SANDBOX/ssh.log"
  assert_output 0
  TZ=UTC run "$SUBJECT" chain --check --kpi prio_default
  assert_success
  assert_output ''
  # a holder that does not answer leaves prio_default unread, never this machine's 2
  printf '#!/usr/bin/env bash\nexit 255\n' > "$SANDBOX/bin/ssh"
  TZ=UTC run "$SUBJECT" prio-defaults
  assert_failure 1
  TZ=UTC run "$SUBJECT" chain --json
  assert_equal "$(jq -c '.prio_default["7d"]' <<<"$output")" null
}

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
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}]' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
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
  # a drop on day 8 starts the record before the 7d window, so 7d has a whole week to read (ar-10435) and the drop falls outside it
  { ev dropped a0 "$(day 8)"; ev added a1 "$(day 1)"; ev added a2 "$(day 1)"; ev done a1 "$(day 1)"; } > "$HOLDER_RECORD"
}

@test "holder: the churn rows of kpi and churn read the holder's record (kpi-live, churn, ar-9017)" {
  churn_holder_fixture
  filed() { BENCH_HOLDER_HOP=1 "$SUBJECT" kpi --json | jq -c '.churn_filed_per_closed["7d"]'; }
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
  jq -cn --arg d "$(date -d "@$((T0 - 86400))" +%F)" '{rows: [{profile: "personal", project: "game", owner: "agent", state: "open", id: "g-5001", since: $d, tags: []}]}' > "$BJSON"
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

@test "holder: landed scores an item's row source from the holder's record (ar-9017)" {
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
