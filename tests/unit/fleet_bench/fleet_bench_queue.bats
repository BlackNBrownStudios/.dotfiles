#!/usr/bin/env bats
# fleet-bench, queue and requests (lib/kpi.sh): agent-queue stats for the week and the human's requests with their chains.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 11 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

qstats_fixture() {
  jq -nc '{since: "2026-10-20", active: {queued: 4, running: 1, waiting: 1}, done: {ok: 3, failed: 1, cancelled: 1},
    wait_minutes_median: 12, wait_minutes_p90: 150, started_at_once: 3, run_minutes_median: 40, to_pr_minutes_median: 95,
    sitting: {queued: 4, runnable: 2, held: 2, held_by: {after: 2}, runnable_age_minutes_median: 300,
      oldest_runnable: [{slug: "q1", project: "game", minutes: 800}]},
    per_day: {"2026-10-26": 2, "2026-10-27": 3},
    by_project: {game: {done: 3, ok: 2, failed: 1, cancelled: 0, prs: 2, wait_minutes_median: 10, to_pr_minutes_median: 95},
                 app: {done: 2, ok: 1, failed: 0, cancelled: 1, prs: 0, wait_minutes_median: 30, to_pr_minutes_median: null}},
    by_source: {human: {done: 4, ok: 3, failed: 1, cancelled: 0, prs: 2, wait_minutes_median: 12, to_pr_minutes_median: 95},
                shepherd: {done: 1, ok: 0, failed: 0, cancelled: 1, prs: 0, wait_minutes_median: null, to_pr_minutes_median: null}},
    done_by_tag: {}}' > "$QSTATS"
}

@test "queue prints the week from agent-queue stats since BENCH_QUEUE_DAYS ago, --json passes it through" {
  qstats_fixture
  run env BENCH_NOW=$T0 "$SUBJECT" queue
  assert_success
  assert_output 'queue 7d: 5 done (3 ok, 1 failed, 1 cancelled), 2 with a PR, 0.7/day, wait median 12m p90 2h (3 started at once), to PR median 95m; sitting: 2 can start, oldest 13h'
  [ "$(cat "$QSTATS.since")" = "$(date -d "@$((T0 - 7 * 86400))" +%F)" ]
  run env BENCH_NOW=$T0 "$SUBJECT" queue --json
  assert_success
  [ "$(jq -r '.by_project.game.prs' <<<"$output")" = 2 ]
  run "$SUBJECT" queue --bogus
  assert_failure 2
}

@test "the scorecard's queue section tables outcomes by project and source, and says ? when agent-queue is unreadable" {
  qstats_fixture
  source "$SUBJECT_SRC"
  run queue_section "$T0"
  assert_success
  assert_line --index 0 '## Queue'
  assert_line '- active now: queued 4, running 1, waiting 1'
  assert_line '- per day: 2026-10-26 2, 2026-10-27 3'
  assert_line '- queue 7d: 5 done (3 ok, 1 failed, 1 cancelled), 2 with a PR, 0.7/day, wait median 12m p90 2h (3 started at once), to PR median 95m; sitting: 2 can start, oldest 13h'
  assert_line '| game | 3 | 2 | 1 | 0 | 2 | 10m | 95m |'
  assert_line '| app | 2 | 1 | 0 | 1 | 0 | 30m | - |'
  assert_line '| shepherd | 1 | 0 | 0 | 1 | 0 | - | - |'
  rm "$QSTATS"
  run queue_section "$T0"
  assert_success
  assert_output --partial '- queue 7d: ? (`agent-queue stats` unreadable)'
  run "$SUBJECT" queue
  assert_failure 1
}

@test "queue reads the real agent-queue's store: an item done with a PR counts as one" {
  sandbox_split_tool agent-queue
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_PROJECT_MAP="$SANDBOX/map.json"
  echo '{"paths": {"/x/game": "game"}}' > "$AGENT_QUEUE_PROJECT_MAP"
  export BENCH_QUEUE_STATS_CMD="agent-queue stats --json"
  agent-queue add --project game --slug landed "landed"
  agent-queue add --project game --slug waiting "still queued"
  agent-queue move landed running
  agent-queue set landed pr=901 merged=0123abcd
  agent-queue move landed "done" --status ok
  run env BENCH_NOW=$T0 "$SUBJECT" queue
  assert_success
  assert_output --partial 'queue 7d: 1 done (1 ok, 0 failed, 0 cancelled), 1 with a PR'
  run env BENCH_NOW=$T0 "$SUBJECT" queue --json
  [ "$(jq -r '.active.queued' <<<"$output")" = 1 ]
}

# --- requests: the head of every shepherd summary ---

requests_setup() {
  export BENCH_ITEMS_CMD=items-stub BENCH_DONE_ITEMS_CMD=done-stub FLEET_STATE_FILE="$SANDBOX/state.json"
  export TZ=UTC FLEET_SHEPHERD_DIR="$SANDBOX/shepherd" BENCH_NOW=$(date -d 2026-11-04T23:00:00Z +%s)
  ITEMS="$SANDBOX/items.jsonl" DONE="$SANDBOX/done.jsonl"
  items_stub; : > "$DONE"
  printf '#!/usr/bin/env bash\necho "$*" >> "%s.calls"\ncat "%s"\n' "$DONE" "$DONE" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  echo '{"sessions":[]}' > "$FLEET_STATE_FILE"
}

@test "requests: a plan chain is one row with its place, session, PR, ETA and report" {
  requests_setup
  row s28 lab/game-agent-28:1 0 5 > "$SNAP"
  "$SUBJECT" sample
  item ci-p1 running urgent shepherd '{"session":"lab:game-agent-28","sessions":"sid-0 sid-28","report":"https://claude.ai/artifact/1"}' >> "$ITEMS"
  item ci-p2 queued urgent shepherd '{"after":"ci-p1","hold":"after ci-p1"}' >> "$ITEMS"
  item ci-p3 queued urgent shepherd '{"after":"ci-p2","hold":"after ci-p2"}' >> "$ITEMS"
  jq -n '{sessions: [{target: "lab/game-agent-28:1", session_id: "sid-28", bucket: "NEEDS", pr: "12", pr_state: "OPEN", ci: "PASS",
    reason: "waiting on a prompt or permission"}]}' > "$FLEET_STATE_FILE"
  run "$SUBJECT" requests --json
  assert_success
  [ "$(jq -c '.active | map(.request)' <<<"$output")" = '["ci"]' ]
  [ "$(jq -r '.active[0] | "\(.n)/\(.m) \(.state) \(.bucket) \(.pr) \(.ci) \(.waits)"' <<<"$output")" = "1/3 running NEEDS 12 PASS a prompt or permission" ]
  [ "$(jq -r '.active[0].eta != null' <<<"$output")" = true ]
  run "$SUBJECT" requests
  assert_line --index 0 "## Your requests"
  assert_line --index 1 --regexp '^- ci, 1 of 3, running/NEEDS, lab:game-agent-28, PR #12 CI PASS, ETA .*, waits on: a prompt or permission, report: https://claude.ai/artifact/1$'
}

@test "requests: only urgent items from the human or the shepherd count, and the shepherd's lead, each in queue order" {
  requests_setup
  item old-ask running urgent human >> "$ITEMS"
  item new-ask queued urgent human '{"queued":"2026-11-04T20:00:00Z"}' >> "$ITEMS"
  item via-shepherd queued urgent shepherd '{"queued":"2026-11-04T12:00:00Z"}' >> "$ITEMS"
  item later-shepherd queued urgent shepherd '{"queued":"2026-11-04T21:00:00Z"}' >> "$ITEMS"
  item routine running high human >> "$ITEMS"
  item board-row running urgent board:game:abc >> "$ITEMS"
  run "$SUBJECT" requests --json
  assert_success
  [ "$(jq -c '.active | map(.request)' <<<"$output")" = '["via-shepherd","later-shepherd","old-ask","new-ask"]' ]
}

@test "requests: a same-prefix item not linked by after: is its own row, and a chain reads a plan's last phase" {
  requests_setup
  item plan-p2 running urgent human >> "$ITEMS"
  item plan-p5 queued urgent human >> "$ITEMS"
  item wide-p5 running urgent human '{"phases":"5 6 7"}' >> "$ITEMS"
  item blossom-p3 running urgent human >> "$ITEMS"
  item blossom-p4 queued high human '{"after":"blossom-p3"}' >> "$ITEMS"
  item blossom-p6 queued high human '{"after":"blossom-p4"}' >> "$ITEMS"
  run "$SUBJECT" requests --json
  assert_success
  [ "$(jq -c '.active | map(.request) | sort' <<<"$output")" = '["blossom","plan-p2","plan-p5","wide-p5"]' ]
  [ "$(jq -r '.active[] | select(.request == "blossom") | "\(.n) of \(.m)"' <<<"$output")" = "3 of 6" ]
  [ "$(jq -r '.active[] | select(.request == "wide-p5") | "\(.n) of \(.m)"' <<<"$output")" = "5 of 7" ]
}

@test "requests: an open chain keeps the report of its finished phase and is not listed as finished" {
  requests_setup
  item ci-p1 done urgent shepherd '{"status":"ok","pr":"7","finished":"2026-11-04T22:00:00Z","report":"https://r/1"}' >> "$DONE"
  item ci-p2 running urgent shepherd '{"after":"ci-p1"}' >> "$ITEMS"
  run "$SUBJECT" requests --json --since 2026-11-04T21:00:00Z
  assert_success
  [ "$(jq -r '.active[0] | "\(.n) of \(.m) \(.report)"' <<<"$output")" = "2 of 2 https://r/1" ]
  [ "$(jq '.finished | length' <<<"$output")" = 0 ]
}

@test "requests: what finished since T carries its outcome, and T defaults to the last rundown" {
  requests_setup
  item shipped done urgent human '{"status":"ok","pr":"7","finished":"2026-11-04T22:30:00Z"}' >> "$DONE"
  item broke done urgent shepherd '{"status":"failed","finished":"2026-11-04T22:40:00Z"}' >> "$DONE"
  item told done urgent human '{"status":"ok","finished":"2026-11-04T20:00:00Z"}' >> "$DONE"
  item routine done high human '{"status":"ok","finished":"2026-11-04T22:30:00Z"}' >> "$DONE"
  mkdir -p "$FLEET_SHEPHERD_DIR/rundowns"
  touch -d 2026-11-04T21:00:00Z "$FLEET_SHEPHERD_DIR/rundowns/2026-11-04T2100Z.md"
  run "$SUBJECT" requests --json
  assert_success
  [ "$(jq -r '.finished | map("\(.request) \(.outcome) \(.prs | join(","))") | join("; ")' <<<"$output")" = "broke failed ; shipped ok 7" ]
  run "$SUBJECT" requests --since 2026-11-04T22:35:00Z
  assert_output --partial "No urgent request is active."
  assert_line --regexp '^- broke, failed, no PR, '
  refute_output --partial "shipped"
}

@test "requests: reads done items from the oldest live chain, and an unlinked item widens nothing" {
  requests_setup
  item lone running urgent human '{"queued":"2026-10-20T10:00:00Z"}' >> "$ITEMS"
  item blossom-p3 running urgent human '{"queued":"2026-11-02T10:00:00Z","after":"blossom-p2"}' >> "$ITEMS"
  run "$SUBJECT" requests --since 2026-11-04T21:00:00Z
  assert_success
  run cat "$DONE.calls"
  assert_output "--since 2026-11-02"
}

@test "requests: an item joins its session row by its Claude session ids, never by window name" {
  requests_setup
  item ask running urgent human '{"session":"lab:game-agent-28","sessions":"sid-mine"}' >> "$ITEMS"
  jq -n '{sessions: [{target: "lab/game-agent-28:1", session_id: "sid-other", bucket: "NEEDS", reason: "waiting on a prompt"}]}' > "$FLEET_STATE_FILE"
  run "$SUBJECT" requests --json
  assert_success
  [ "$(jq -r '.active[0].bucket' <<<"$output")" = null ]
  jq -n '{sessions: [{target: "lab/somewhere-else:1", session_id: "sid-mine", bucket: "NEEDS", reason: "waiting on a prompt"}]}' > "$FLEET_STATE_FILE"
  run "$SUBJECT" requests --json
  [ "$(jq -r '.active[0].bucket' <<<"$output")" = NEEDS ]
}

@test "requests: a fleet state over the 128 KB argument cap still reads" {
  requests_setup
  item ci-p1 running urgent shepherd '{"session":"lab:game-agent-28","sessions":"sid-28"}' >> "$ITEMS"
  jq -n '{sessions: ([range(0; 2000) | {target: "lab/other-\(.):1", session_id: "sid-o\(.)", bucket: "WORKING", reason: ("x" * 100)}]
    + [{target: "lab/game-agent-28:1", session_id: "sid-28", bucket: "NEEDS", reason: "waiting on a prompt"}])}' > "$FLEET_STATE_FILE"
  [ "$(wc -c < "$FLEET_STATE_FILE")" -gt 131072 ]
  run "$SUBJECT" requests --json
  assert_success
  [ "$(jq -r '.active[0].bucket' <<<"$output")" = NEEDS ]
}

@test "requests: an unreadable queue fails rather than reading as no requests" {
  requests_setup
  export BENCH_ITEMS_CMD=false
  run "$SUBJECT" requests
  assert_failure
  assert_output --partial "the agent queue is unreadable"
  refute_output --partial "No urgent request"
}
