#!/usr/bin/env bats
# fleet-bench, epic idle (bench/epic_idle.rs, gathered by native/epics_run.rs): last_moved, idle_h, head and blocked_by on `epics`, and the epic_idle_h chain KPI over them.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.

load 'common'
bats_require_minimum_version 1.5.0

# iso <seconds before T0> -> that time as ISO UTC
iso() { date -u -d "@$((T0 - $1))" +%Y-%m-%dT%H:%M:%SZ; }

# ask_line <id> <status> [answered ISO] [parked ISO] -> one agent-ask list --all line: 34 tab columns, id in 1,
# status in 4, answered_at in 9, parked_until in 27
ask_line() {
  local c=() i
  for i in $(seq 1 34); do c+=(""); done
  c[0]=$1 c[3]=$2 c[8]=${3:-} c[26]=${4:-}
  (IFS=$'\t'; printf '%s\n' "${c[*]}")
}

# idle_fixture: the ar-8003 stall of 12-10..12-16 as one project. Epic gm-1 (filed 10 days before T0) has a done row
# gm-2, closed 6 days before T0, its last move, and its head gm-3, an agent row whose queued item q1 waits on ask
# pNWnAJ, parked for 2 days; gm-4 waits after gm-3. Epic gm-20 has an agent row gm-21 that merged 2 hours before T0,
# so it moved today. Epic gm-30 holds only a human row. The chain record starts 7 days before T0.
idle_fixture() {
  kpi_setup
  mkdir -p "$SANDBOX/lab/game" "$FLEET_BENCH_DIR"
  printf 'epic_idle_h_max=24\n' >> "$KPI_THRESHOLDS"
  # BENCH_PROJECTS_CMD (every sheet counted) stays false: the epics page asks only where the projects are
  export BENCH_PROJECT_DIRS_CMD=projects-stub BENCH_ROADMAP_CMD=roadmap-stub BENCH_ALL_ITEMS_CMD=all-items-stub BENCH_BOARD_CMD=board-stub
  jq -cn --arg d "$SANDBOX/lab/game" '[{name: "game", profile: "lab", dir: $d}]' > "$SANDBOX/projects.json"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/projects.json" > "$SANDBOX/bin/projects-stub"
  printf '#!/usr/bin/env bash\n[ "$1 $2" = "game --json" ] && cat "%s"\n' "$SANDBOX/roadmap.json" > "$SANDBOX/bin/roadmap-stub"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/all-items.jsonl" > "$SANDBOX/bin/all-items-stub"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/board.json" > "$SANDBOX/bin/board-stub"
  chmod +x "$SANDBOX/bin/projects-stub" "$SANDBOX/bin/roadmap-stub" "$SANDBOX/bin/all-items-stub" "$SANDBOX/bin/board-stub"
  jq -n '[{version: "v1", epics: [
      {id: "gm-1", title: "Queue crate", version: "v1", open: 2, done: 1, open_weight: 2, done_weight: 1, verified: false, proof: ""},
      {id: "gm-20", title: "Moved today", version: "v1", open: 1, done: 0, open_weight: 1, done_weight: 0, verified: false, proof: ""},
      {id: "gm-30", title: "Human only", version: "v1", open: 1, done: 0, open_weight: 1, done_weight: 0, verified: false, proof: ""}],
    closed_epics: [], rows: [
      {id: "gm-2", kind: "feat", title: "done", parent: "gm-1", size: "s", weight: 1, state: "done", prs: ["101"]},
      {id: "gm-3", kind: "feat", title: "head", parent: "gm-1", size: "s", weight: 1, state: "open", prs: []},
      {id: "gm-4", kind: "feat", title: "after head", parent: "gm-1", size: "s", weight: 1, state: "open", prs: []},
      {id: "gm-21", kind: "feat", title: "merged today", parent: "gm-20", size: "s", weight: 1, state: "open", prs: []},
      {id: "gm-31", kind: "decide", title: "the human picks", parent: "gm-30", size: "s", weight: 1, state: "open", prs: []}]}]' > "$SANDBOX/roadmap.json"
  board_rows '["of/gm-1"]'
  jq -cn '{slug: "q1", project: "game", mode: "oneshot", state: "queued", row: "game:gm-3", ask: "pNWnAJ",
           tags: "ask/pNWnAJ/yes/no", hold: "ask/pNWnAJ/yes/no (pending)"}' > "$SANDBOX/all-items.jsonl"
  { ask_line pNWnAJ pending "" "$(iso -172800)"; ask_line qAt5eB pending; } > "$ASKSALL"
  { jq -cn --arg ts "$(iso 604800)" '{ts: $ts, action: "added", from: "game", id: "gm-1"}'
    jq -cn --arg ts "$(iso 518400)" '{ts: $ts, action: "done", from: "game", id: "gm-2"}'
    jq -cn --arg ts "$(iso 7200)" '{ts: $ts, action: "merged", from: "game", id: "gm-21"}'; } > "$BENCH_INGEST"
}

# board_rows <gm-3's tags as a JSON array>: the board feed, its open rows with their owners and gates
board_rows() {
  jq -cn --argjson g3 "$1" --arg filed "$(date -u -d "@$((T0 - 864000))" +%F)" '{rows: [
    {project: "game", id: "gm-1", owner: "human", state: "open", type: "epic", tags_cased: [], since: $filed},
    {project: "game", id: "gm-3", owner: "agent", state: "open", type: "feat", tags_cased: $g3, since: $filed},
    {project: "game", id: "gm-4", owner: "agent", state: "open", type: "feat", tags_cased: ["of/gm-1", "after/gm-3"], since: $filed},
    {project: "game", id: "gm-20", owner: "human", state: "open", type: "epic", tags_cased: [], since: $filed},
    {project: "game", id: "gm-21", owner: "agent", state: "open", type: "feat", tags_cased: ["of/gm-20"], since: $filed},
    {project: "game", id: "gm-30", owner: "human", state: "open", type: "epic", tags_cased: [], since: $filed},
    {project: "game", id: "gm-31", owner: "human", state: "open", type: "decide", tags_cased: ["of/gm-30"], since: $filed}]}' > "$SANDBOX/board.json"
}

# idle_of -> each epic of the last epics --json as {id: [idle_h, idle_counts, head, blocked_by]}
idle_of() { jq -c '[.projects[].epics[] | {key: .id, value: [.idle_h, .idle_counts, .head, .blocked_by]}] | from_entries' <<<"$output"; }

@test "epics: the ar-8003 replay names its head and the ask that holds it, pNWnAJ then qAt5eB, and an epic that moved today is not idle" {
  idle_fixture
  run "$SUBJECT" epics --json
  assert_success
  run idle_of
  assert_output '{"gm-1":[144,true,"gm-3",["ask pNWnAJ, parked to '"$(date -d "@$((T0 + 172800))" '+%m-%d %H:%M')"'"]],"gm-20":[2,true,"gm-21",["no owner"]],"gm-30":[168,false,null,[]]}'
  run jq -c '.projects[0].epics[0].last_moved == '"$((T0 - 518400))"' and .idle_sources.read' <<<"$("$SUBJECT" epics --json)"
  assert_output true
  # 12-14: pNWnAJ is closed and the row's gate moves to a line of decision sheet qAt5eB, which the item's hold names
  sed -i 's/^pNWnAJ\tpending/pNWnAJ\tcancelled/' "$ASKSALL"
  board_rows '["of/gm-1", "ask/qAt5eB/2"]'
  jq -cn '{slug: "q1", project: "game", mode: "oneshot", state: "queued", row: "game:gm-3",
           hold: "takes gm-3, whose gate #ask/qAt5eB/2 waits: ask qAt5eB=2 (pending)"}' > "$SANDBOX/all-items.jsonl"
  run "$SUBJECT" epics --json
  run idle_of
  assert_output --partial '"gm-1":[144,true,"gm-3",["ask qAt5eB"]]'
  # the text view says it on the epic's line
  run "$SUBJECT" epics
  assert_success
  assert_line --partial 'gm-1  Queue crate  [rows]  1/3'
  assert_line --partial 'idle 144h, blocked by ask qAt5eB'
}

@test "epics: blocked_by follows an after/ gate to the cause, and ends at the queue position, a running item or no owner" {
  idle_fixture
  # gm-4 filed first is the head now; it waits after gm-3, whose item is held only by its place in the queue
  jq -c '.rows |= map(if .id == "gm-4" then .since = "2020-01-01" else . end)' "$SANDBOX/board.json" > "$SANDBOX/b" && mv "$SANDBOX/b" "$SANDBOX/board.json"
  jq -cn '{slug: "q0", project: "game", mode: "oneshot", state: "queued", row: "game:x-1"},
          {slug: "q1", project: "game", mode: "oneshot", state: "queued", row: "game:gm-3"}' > "$SANDBOX/all-items.jsonl"
  run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics[0] | [.head, .blocked_by]' <<<"$output"
  assert_output '["gm-4",["after gm-3","queued q1, #2 of 2"]]'
  # an item running on one of its rows moves the epic: it counts as no idle epic
  jq -cn --arg s "$(iso 60)" '{slug: "q1", project: "game", mode: "oneshot", state: "running", row: "game:gm-3", started: $s}' > "$SANDBOX/all-items.jsonl"
  run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics[0] | [.idle_h, .idle_counts, .blocked_by]' <<<"$output"
  assert_output '[0,false,["after gm-3","running q1"]]'
  # with no item and no gate left, nothing owns the head
  : > "$SANDBOX/all-items.jsonl"
  board_rows '["of/gm-1"]'
  run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics[0].blocked_by' <<<"$output"
  assert_output '["no owner"]'
}

@test "epics: blocked_by follows an after/ gate into another project's row, and names a review item's merge ask and validate item (ar-10887)" {
  idle_fixture
  # mkt-57 read "no owner" behind #after/db-722, a dodginballs row; here gm-3 waits after ot-5, a row of project other
  : > "$SANDBOX/all-items.jsonl"
  board_rows '["of/gm-1", "after/ot-5"]'
  jq -c '.rows += [{project: "other", id: "ot-5", owner: "agent", state: "open", type: "feat", tags_cased: ["ask/oAsk01/2"], since: "2020-01-01"}]' "$SANDBOX/board.json" > "$SANDBOX/b" && mv "$SANDBOX/b" "$SANDBOX/board.json"
  ask_line oAsk01 pending > "$ASKSALL"
  run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics[0].blocked_by' <<<"$output"
  assert_output '["after ot-5","ask oAsk01"]'
  # hc-2265 and ar-9908 read "review": the first waited on merge ask tqafjg, the second on its queued validate item
  board_rows '["of/gm-1"]'
  jq -cn '{slug: "q1", project: "game", mode: "oneshot", state: "review", row: "game:gm-3", pr: "o/r#7",
           merge_ask: "mAsk01 4bc4e3c", validate: "v1"},
          {slug: "v1", project: "game", mode: "oneshot", state: "queued", after: "q1", review_pr: "o/r#7", hold: "after q1"}' > "$SANDBOX/all-items.jsonl"
  ask_line mAsk01 pending > "$ASKSALL"
  run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics[0].blocked_by' <<<"$output"
  assert_output '["review q1 (o/r#7)","ask mAsk01","queued v1, #1 of 1"]'
  # once the merge is approved and the validate item runs, review names only the running check, found by its after: link
  ask_line mAsk01 answered "$(iso 60)" > "$ASKSALL"
  jq -c 'if .slug == "v1" then .state = "running" | .tags = "validate" else del(.validate) end' "$SANDBOX/all-items.jsonl" > "$SANDBOX/i" && mv "$SANDBOX/i" "$SANDBOX/all-items.jsonl"
  run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics[0].blocked_by' <<<"$output"
  assert_output '["review q1 (o/r#7)","running v1"]'
}

@test "chain: epic_idle_h trips past its bound with a RED line naming the epic, its head and blocked_by, a sample keeps that ask for the hub, and it clears once the answer lands (negative control)" {
  idle_fixture
  run "$SUBJECT" chain --check --kpi epic_idle_h
  assert_failure 1
  assert_line 'epic_idle_h 144 (max 24)'
  assert_line 'RED epic game/gm-1: head gm-3, blocked by ask pNWnAJ'
  refute_line --partial 'gm-20'
  # a sample keeps the ask that holds it, for the hub's Needs you
  rowj 'phases_done: 0' > "$SNAP"
  run sample_at 0
  assert_success
  refute_output --partial 'epic idle:'
  run jq -c . "$FLEET_BENCH_DIR/epic-idle.json"
  assert_output "{\"at\":$T0,\"holds\":[{\"ask\":\"pNWnAJ\",\"epic\":\"gm-1\",\"idle_h\":144}]}"
  # 12-16: the human answers qAt5eB an hour before T0, and its answer is the epic's move
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  board_rows '["of/gm-1", "ask/qAt5eB/2"]'
  { ask_line pNWnAJ cancelled; ask_line qAt5eB answered "$(iso 3600)"; } > "$ASKSALL"
  : > "$SANDBOX/all-items.jsonl"
  run "$SUBJECT" chain --check --kpi epic_idle_h
  assert_success
  assert_output ''
  run "$SUBJECT" chain --json --kpi epic_idle_h
  run jq -c '.epic_idle_h | [.["7d"], .status]' <<<"$output"
  assert_output '[2,"ok"]'
  # a sample that cannot read them leaves the last file, whose old time the hub reads as stale
  sed -i '/epic_idle_h_max/d' "$KPI_THRESHOLDS"
  run sample_at 600
  assert_output --partial 'the last file stays'
  run jq .at "$FLEET_BENCH_DIR/epic-idle.json"
  assert_output "$T0"
}

@test "chain: epic_idle_h pages a stall within a day: an epic idle 30h trips naming its head and blocked_by, one idle 20h does not (ar-10453)" {
  idle_fixture
  # gm-2, gm-1's last move, closed 30 hours before T0
  ingest_at() {
    { jq -cn --arg ts "$(iso 604800)" '{ts: $ts, action: "added", from: "game", id: "gm-1"}'
      jq -cn --arg ts "$(iso "$1")" '{ts: $ts, action: "done", from: "game", id: "gm-2"}'
      jq -cn --arg ts "$(iso 7200)" '{ts: $ts, action: "merged", from: "game", id: "gm-21"}'; } > "$BENCH_INGEST"
  }
  ingest_at 108000
  run "$SUBJECT" chain --check --kpi epic_idle_h
  assert_failure 1
  assert_line 'epic_idle_h 30 (max 24)'
  assert_line 'RED epic game/gm-1: head gm-3, blocked by ask pNWnAJ'
  # closed 20 hours before T0: under the bound, no page
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  ingest_at 72000
  run "$SUBJECT" chain --check --kpi epic_idle_h
  assert_success
  assert_output ''
}

@test "chain: epic_idle_h reads ? when the chain record cannot be read, and --check says it is unreadable" {
  idle_fixture
  rm -f "$BENCH_INGEST"
  run "$SUBJECT" chain --check --kpi epic_idle_h
  assert_failure 2
  assert_output --partial 'unreadable: epic_idle_h'
}
