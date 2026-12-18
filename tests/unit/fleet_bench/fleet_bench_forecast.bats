#!/usr/bin/env bats
# fleet-bench, throughput and forecasts (lib/forecast.sh): merges per hour, flow, forecast and vs, epics; the findings that read merges.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 37 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

# merge_repo <dir> <epoch>...: a clone of a local remote holding one commit per epoch
merge_repo() {
  local dir="$1" e; shift
  git init -q --bare -b main "$dir.git"
  git clone -q "$dir.git" "$dir" 2>/dev/null
  for e in "$@"; do
    GIT_AUTHOR_DATE="$e +0000" GIT_COMMITTER_DATE="$e +0000" git -C "$dir" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$e"
  done
  git -C "$dir" push -q origin HEAD:main
  git -C "$dir" remote set-head origin main
}

live_merges() {
  unset BENCH_MERGES_TSV
  export BENCH_PROJECT_MAP="$SANDBOX/map.json"
  mkdir -p "$FLEET_BENCH_DIR"
  merge_repo "$SANDBOX/plat" $((T0 - 108000)) $((T0 - 1800))
  jq -n --arg p "$SANDBOX/plat" '{paths: {($p): "bnb-platform"}, trackers: {"bnb-platform": {names: ["platform"]}}}' > "$BENCH_PROJECT_MAP"
  printf '{"epoch":%s,"project":"platform","bucket":"WORKING"}\n' $((T0 - 600)) $((T0 - 118000)) > "$FLEET_BENCH_DIR/progress.jsonl"
}

@test "throughput: merges come from git, reaching a repo through another spelling in the map" {
  live_merges
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_success
  assert_output --partial 'merges/h: platform 0.5'
}

@test "throughput: --from older than a day counts the whole window" {
  live_merges
  BENCH_NOW=$T0 run "$SUBJECT" throughput --from $((T0 - 120000)) --to "$T0"
  assert_output --partial 'merges/h: platform 0.1'
}

@test "throughput: a repo with no clone on this machine reads unread, never merges: none (nc-56)" {
  live_merges
  rm -rf "$SANDBOX/plat"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_success
  assert_line 'merges: none in the repos read'
  refute_line 'merges: none'
  assert_line 'merges unread (no mapped repo, or no clone here that fetches): platform'
}

@test "throughput: a readable repo keeps its merges/h beside an unmapped project's unread line (nc-56)" {
  live_merges
  printf '{"epoch":%s,"project":"unmapped","bucket":"WORKING"}\n' $((T0 - 600)) >> "$FLEET_BENCH_DIR/progress.jsonl"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_line 'merges/h: platform 0.5'
  assert_line 'merges unread (no mapped repo, or no clone here that fetches): unmapped'
}

@test "throughput: an unreadable project map is named as such, never as a project (nc-56)" {
  live_merges
  export BENCH_PROJECT_MAP="$SANDBOX/gone.json"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_line 'merges unread: the project map is unreadable'
}

@test "throughput: a wait with no slot row of its own gets its own line, the gate subset beside the unity pool (ar-3437)" {
  live_merges
  jq -n '{status: "success", data: {result: [{metric: {__name__: "cc:pool_slots", pool: "unity"}, value: [1, "20"]}]}}' > "$SANDBOX/slots.json"
  jq -n '{status: "success", data: {result: [["unity", "0.9", "2400"], ["unity", "0.5", "0"], ["unity-gate", "0.9", "600"],
    ["unity-gate", "0.5", "0"], ["unity-full", "0.9", "6000"], ["unity-full", "0.5", "420"], ["lone", "0.9", "60"]]
    | map({metric: {pool: .[0], quantile: .[1]}, value: [1, .[2]]})}}' > "$SANDBOX/queue.json"
  stub_prom "case \"\$*\" in *query=label_replace\(github_job_queue_seconds,*) cat '$SANDBOX/queue.json' ;; *) cat '$SANDBOX/slots.json' ;; esac"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_success
  assert_line 'pool unity: now 0 waiting, 0 running; finished jobs waited p50 0m, p90 40m (24h)'
  assert_line 'wait unity-gate: finished jobs waited p50 0m, p90 10m (24h)'
  assert_line 'wait unity-full: finished jobs waited p50 7m, p90 1.7h (24h)'
  refute_line --partial 'wait unity:'
  refute_line --partial 'wait lone'   # a wait missing a quantile is skipped, never a jq error that loses the report
  # the waits are their own query, so an unreadable snapshot still prints them
  stub_prom "case \"\$*\" in *query=label_replace\(github_job_queue_seconds,*) cat '$SANDBOX/queue.json' ;; *) exit 7 ;; esac"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_success
  assert_line 'pool and hosts: prometheus unreadable'
  assert_line 'wait unity-gate: finished jobs waited p50 0m, p90 10m (24h)'
  assert_line 'wait unity: finished jobs waited p50 0m, p90 40m (24h)'
}

@test "throughput: the hosted pool, with no slot row, prints its live waiting count beside its 24h wait on one line (ar-5963)" {
  live_merges
  jq -n '{status: "success", data: {result: ([["cc:pool_slots", "unity", "20"], ["cc:pool_waiting", "github-hosted", "5"],
    ["cc:pool_oldest_wait_seconds", "github-hosted", "720"], ["cc:pool_done_24h", "github-hosted", "40"], ["cc:pool_done_24h", "unity", "9"]]
    | map({metric: {__name__: .[0], pool: .[1]}, value: [1, .[2]]}))}}' > "$SANDBOX/snap.json"
  jq -n '{status: "success", data: {result: [["github-hosted", "0.5", "2"], ["github-hosted", "0.9", "147"], ["unity", "0.5", "0"],
    ["unity", "0.9", "2400"], ["unity-gate", "0.5", "0"], ["unity-gate", "0.9", "600"]]
    | map({metric: {pool: .[0], quantile: .[1]}, value: [1, .[2]]})}}' > "$SANDBOX/queue.json"
  stub_prom "case \"\$*\" in *query=label_replace\(github_job_queue_seconds,*) cat '$SANDBOX/queue.json' ;; *) cat '$SANDBOX/snap.json' ;; esac"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_success
  # live waiting first, labelled now; the quantile over finished jobs after it, labelled 24h. No running
  # count: cc:pool_busy has no hosted row, and a 0 there would be a second contradiction.
  assert_line 'pool github-hosted: now 5 waiting, oldest 12m; finished jobs waited p50 0m, p90 2m (24h)'
  assert_line 'pool unity: now 0 waiting, 0 running; finished jobs waited p50 0m, p90 40m (24h)'
  assert_line 'wait unity-gate: finished jobs waited p50 0m, p90 10m (24h)'
  refute_line --partial 'wait github-hosted'
  # with --to the snapshot is of that moment, never labelled now
  BENCH_NOW=$T0 run "$SUBJECT" throughput --from $((T0 - 3600)) --to "$T0"
  assert_success
  assert_line --regexp '^pool github-hosted: at [A-Z][a-z]{2} [0-9]{2}:[0-9]{2} 5 waiting, oldest 12m; finished jobs waited p50 0m, p90 2m \(24h\)$'
  # idle, the hosted pool keeps its line from the jobs it ran in 24h, and reads 0 waiting rather than vanishing
  jq '.data.result |= map(select(.metric.__name__ | test("waiting|oldest") | not))' "$SANDBOX/snap.json" > "$SANDBOX/idle.json"
  stub_prom "case \"\$*\" in *query=label_replace\(github_job_queue_seconds,*) cat '$SANDBOX/queue.json' ;; *) cat '$SANDBOX/idle.json' ;; esac"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_success
  assert_line 'pool github-hosted: now 0 waiting; finished jobs waited p50 0m, p90 2m (24h)'
  # Prometheus snapshot unreadable: still exit 0, and the exporter wait prints on its own line
  stub_prom "case \"\$*\" in *query=label_replace\(github_job_queue_seconds,*) cat '$SANDBOX/queue.json' ;; *) exit 7 ;; esac"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_success
  assert_line 'pool and hosts: prometheus unreadable'
  assert_line 'wait github-hosted: finished jobs waited p50 0m, p90 2m (24h)'
}

@test "findings: a repo that cannot be fetched is blind, its old refs are not read as no merges" {
  live_merges
  git -C "$SANDBOX/plat" remote set-url origin "$SANDBOX/gone.git"
  BENCH_NOW=$T0 "$SUBJECT" findings --run
  run jq -r .scope "$FLEET_BENCH_DIR/findings.jsonl"
  assert_line merges:platform
}

@test "findings: a project with no repo in the map is blind, never quietly skipped" {
  live_merges
  printf '{"epoch":%s,"project":"unmapped","bucket":"WORKING"}\n' $((T0 - 600)) >> "$FLEET_BENCH_DIR/progress.jsonl"
  BENCH_NOW=$T0 "$SUBJECT" findings --run
  run jq -r .scope "$FLEET_BENCH_DIR/findings.jsonl"
  assert_line merges:unmapped
  refute_line merges:platform
}

@test "findings: a worktree name the map lacks reads its repo by the <repo>-<slug> convention, never blind" {
  live_merges
  printf '{"epoch":%s,"project":"%s","bucket":"WORKING"}\n' $((T0 - 600)) platform-agent-40-b $((T0 - 600)) plat-x >> "$FLEET_BENCH_DIR/progress.jsonl"
  BENCH_NOW=$T0 "$SUBJECT" findings --run
  run jq -r 'select(.rule == "blind") | .scope' "$FLEET_BENCH_DIR/findings.jsonl"
  refute_output --partial merges:
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_output --partial 'merges/h: plat 0.5, platform 0.5'
}

@test "throughput: the 10-29 window reads runs, failures, merges, pool and hosts" {
  use_fixture
  BENCH_NOW=$(clock 15:00) run "$SUBJECT" throughput
  assert_success
  assert_line --partial 'local runs: 37/h, 58% not passed'
  assert_line 'merges/h: unity-core-playground 1.5'
  assert_line 'pool unity: now 29 waiting, 7 running, oldest 5.4h'
  assert_line --partial 'razer-laptop 1.4x'
}

@test "throughput: an empty window and a backwards one are told apart" {
  use_fixture
  run "$SUBJECT" throughput --from $((T0 + 10)) --to "$T0"
  assert_failure 2
  run "$SUBJECT" throughput --from $((T0 - 90000)) --to $((T0 - 86400))
  assert_success
  assert_output --partial 'local runs: none recorded'
  assert_output --partial 'merges: none'
}

@test "throughput: a host with no run ledger says unread, not none recorded (ar-4609)" {
  use_fixture
  BENCH_RUNS_TSV="$SANDBOX/absent/runs.tsv" run "$SUBJECT" throughput
  assert_success
  assert_line 'local runs unread: the run ledger is missing on this host'
  refute_output --partial 'none recorded'
}

@test "throughput: a multi-day window with over 128 KB of merge rows still reads (ar-2446)" {
  use_fixture
  export BENCH_MERGES_TSV="$SANDBOX/merges-big.tsv"
  awk -v t="$T0" 'BEGIN { for (i = 0; i < 20000; i++) printf "notes\t%d\n", t - 3600 - i }' > "$BENCH_MERGES_TSV"
  [ "$(wc -c < "$BENCH_MERGES_TSV")" -gt 131072 ]
  run "$SUBJECT" throughput --from $((T0 - 432000)) --to "$T0"
  assert_success
  assert_output --partial 'merges/h: notes 166.7'
}

# rowp <session> <target> <done> <total> <plan> [finished]: a row carrying its plan file
rowp() {
  printf '{"session_id":"%s","target":"%s","project":"%s","bucket":"WORKING","phases_done":%s,"phases_total":%s,"finished":%s,"plan_file":"%s"}\n' \
    "$1" "$2" "$(project_of_target "$2")" "$3" "$4" "${6:-false}" "$5"
}

@test "flow counts ticked, added, removed and started apart, and balances the open phases" {
  rowp a lab/game-agent-1:1 0 4 pa > "$SNAP"; sample_at 0
  { rowp a lab/game-agent-1:1 1 6 pa; rowp b lab/game-agent-2:1 0 3 pb; } > "$SNAP"; sample_at 600
  { rowp a lab/game-agent-1:1 2 5 pa; rowp b lab/game-agent-2:1 1 3 pb; } > "$SNAP"; sample_at 1200
  # a switches plans with 3 open; pb ends with 2 open
  rowp a lab/game-agent-1:1 0 3 pc > "$SNAP"; sample_at 1800
  run env BENCH_NOW=$((T0 + 1800)) "$SUBJECT" flow --from $((T0 + 1)) --json
  assert_success
  run jq -c '{ticked, added, removed, started, started_open, abandoned, resumed, in, open_start, open_end, dropped}' <<<"$output"
  # open at T0 is 4 (first sample at T0 is the window edge, outside it); pb came in inside the window
  # and ended with 2 open, so its 2 are abandoned and kept out of in; pa came in before it
  assert_output '{"ticked":3,"added":2,"removed":1,"started":2,"started_open":6,"abandoned":2,"resumed":0,"in":6,"open_start":4,"open_end":3,"dropped":5}'
  run env BENCH_NOW=$((T0 + 1800)) "$SUBJECT" flow --from $((T0 + 1))
  assert_line '  abandoned: 2 phases came in with plans that ended or were switched away from unfinished, kept out of in'
  refute_line --partial 'resumed:'
}

@test "flow: a plan another session takes up resumes its open phases, never counting them in twice (ar-4991)" {
  # a and b sample one plan through two account plan dirs: b resumes the 2 phases a left
  rowp a lab/game-agent-1:1 0 3 /x/plans/pa.md > "$SNAP"; sample_at 0
  rowp a lab/game-agent-1:1 1 3 /x/plans/pa.md > "$SNAP"; sample_at 600
  rowp b lab/game-agent-2:1 1 3 /y/plans/pa.md > "$SNAP"; sample_at 1200
  rowp b lab/game-agent-2:1 2 3 /y/plans/pa.md > "$SNAP"; sample_at 1800
  run env BENCH_NOW=$((T0 + 1800)) "$SUBJECT" flow --from $((T0 + 1)) --json
  assert_success
  # a was sampled inside the window, so the 2 it left are handed to b, not dropped
  run jq -c '{started, resumed, resumed_plans, handed, abandoned, in, ticked, open_start, open_end, dropped}' <<<"$output"
  assert_output '{"started":1,"resumed":2,"resumed_plans":1,"handed":2,"abandoned":0,"in":0,"ticked":2,"open_start":3,"open_end":1,"dropped":0}'
  run env BENCH_NOW=$((T0 + 1800)) "$SUBJECT" flow --from $((T0 + 1))
  assert_line --partial 'in:  0 phases'
  assert_line --partial '0 plans started with 0 open'
  assert_line '  resumed: 2 phases in 1 plans another session left, taken up again and not counted in again'
  refute_line --partial 'left open by sessions'
  # NEGATIVE CONTROL: b on a plan of its own brings its 2 open phases in as new
  : > "$FLEET_BENCH_DIR/progress.jsonl"
  rowp a lab/game-agent-1:1 0 3 /x/plans/pa.md > "$SNAP"; sample_at 0
  rowp a lab/game-agent-1:1 1 3 /x/plans/pa.md > "$SNAP"; sample_at 600
  rowp b lab/game-agent-2:1 1 3 /y/plans/pb.md > "$SNAP"; sample_at 1200
  rowp b lab/game-agent-2:1 2 3 /y/plans/pb.md > "$SNAP"; sample_at 1800
  run env BENCH_NOW=$((T0 + 1800)) "$SUBJECT" flow --from $((T0 + 1)) --json
  run jq -c '{resumed, in}' <<<"$output"
  assert_output '{"resumed":0,"in":2}'
  # a left before the window began (the start sample holds only c, with nothing open): b brings a's 2 back, so
  # they are resumed but not handed, and nothing drops
  : > "$FLEET_BENCH_DIR/progress.jsonl"
  rowp a lab/game-agent-1:1 0 3 /x/plans/pa.md > "$SNAP"; sample_at 0
  rowp a lab/game-agent-1:1 1 3 /x/plans/pa.md > "$SNAP"; sample_at 600
  rowp c lab/game-agent-3:1 1 1 /z/plans/pz.md > "$SNAP"; sample_at 900
  rowp b lab/game-agent-2:1 1 3 /y/plans/pa.md > "$SNAP"; sample_at 1200
  rowp b lab/game-agent-2:1 2 3 /y/plans/pa.md > "$SNAP"; sample_at 1800
  run env BENCH_NOW=$((T0 + 1800)) "$SUBJECT" flow --from $((T0 + 900)) --json
  run jq -c '{resumed, handed, in, open_start, open_end, dropped}' <<<"$output"
  assert_output '{"resumed":2,"handed":0,"in":0,"open_start":0,"open_end":1,"dropped":0}'
}

@test "flow says not draining when phases come in faster than they tick, and draining otherwise" {
  rowp a lab/game-agent-1:1 0 2 pa > "$SNAP"; sample_at 0
  rowp a lab/game-agent-1:1 1 6 pa > "$SNAP"; sample_at 3600
  run env BENCH_NOW=$((T0 + 3600)) "$SUBJECT" flow --from "$T0"
  assert_line --partial 'not draining (in 4/h, out 1/h)'
  rowp a lab/game-agent-1:1 5 6 pa > "$SNAP"; sample_at 7200
  run env BENCH_NOW=$((T0 + 7200)) "$SUBJECT" flow --from $((T0 + 3600))
  assert_line --partial 'draining 4/h'
}

@test "flow --hourly carries the burn-up: cumulative scope and done per hour" {
  rowp a lab/game-agent-1:1 0 2 pa > "$SNAP"; sample_at 0
  rowp a lab/game-agent-1:1 1 3 pa > "$SNAP"; sample_at 3600
  rowp a lab/game-agent-1:1 3 3 pa > "$SNAP"; sample_at 7200
  run env BENCH_NOW=$((T0 + 7200)) "$SUBJECT" flow --from "$T0" --json --hourly
  run jq -c '[.hourly[] | [.in, .ticked, .scope, .done]]' <<<"$output"
  assert_output '[[1,1,3,1],[0,2,3,3]]'
}

@test "forecast schedules each open phase in plan order with its name, a late one restarting from now" {
  printf '## Phases\n\n- [x] one\n- [ ] two\n- [ ] three\n' > "$SANDBOX/plan-a.md"
  { rowp a lab/game-agent-1:1 1 3 "$SANDBOX/plan-a.md"; row b lab/game-agent-2:1 0 1; } > "$SNAP"; sample_at 0
  # the default 60 min a phase, no calibration yet: a's next phase is due at T0+1h, b's at T0+1h
  run env BENCH_NOW=$((T0 + 600)) "$SUBJECT" forecast --json
  assert_success
  run jq -c '[.schedule[] | [.target, [.phases[] | [.name, .p50 - '"$T0"']]]]' <<<"$output"
  assert_output '[["lab/game-agent-1:1",[["two",3600],["three",7200]]],["lab/game-agent-2:1",[["phase 1",3600]]]]'
  # at T0+1.5h both are late: their current phase is due now and the rest follow at the pace
  run env BENCH_NOW=$((T0 + 5400)) "$SUBJECT" forecast --json
  run jq -c '{open, sessions, last: (.last_p50 - '"$T0"'), median: (.median_p50 - '"$T0"'), a: [.schedule[0].phases[].p50 - '"$T0"']}' <<<"$output"
  assert_output '{"open":3,"sessions":2,"last":9000,"median":7200,"a":[5400,9000]}'
  run env BENCH_NOW=$((T0 + 5400)) "$SUBJECT" forecast
  assert_line --partial 'due now, past their estimate: 2 phases in 2 sessions'
  assert_line --partial 'game-agent-1:1  three'
}

@test "eta --json and forecast give one session the same finish, from the estimate's own seconds a phase (ar-4713)" {
  row a lab/game-agent-1:1 0 4 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 1 4 > "$SNAP"; sample_at 1800
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 4230    # phase 1 took 40.5 min: per_phase_min is stored as 40
  run "$SUBJECT" eta --json
  assert_success
  local eta pm
  eta=$(jq -r .eta_epoch <<<"$output"); pm=$(jq -r .phase_min <<<"$output")
  assert_equal "$eta" $((T0 + 4230 + 2 * 2430))
  assert_equal "$pm" 40
  run env BENCH_NOW=$((T0 + 4230)) "$SUBJECT" forecast --json
  assert_success
  assert_equal "$(jq -r '.schedule[0].finish_p50' <<<"$output")" "$eta"
  assert_equal "$(jq -r '.schedule[0].phases | map(.p50) | join(" ")' <<<"$output")" "$((T0 + 4230 + 2430)) $eta"
}

@test "forecast says not draining when inflow is at or above burn, and gives a drain time otherwise" {
  row a lab/game-agent-1:1 0 2 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 1 6 > "$SNAP"; sample_at 3600
  BENCH_WINDOW_H=1 BENCH_NOW=$((T0 + 3600)) run "$SUBJECT" forecast
  assert_line --partial 'drain: not draining at current inflow (in 4/h, out 1/h)'
  row a lab/game-agent-1:1 5 6 > "$SNAP"; sample_at 7200
  BENCH_WINDOW_H=1 BENCH_NOW=$((T0 + 7200)) run "$SUBJECT" forecast --json
  # 1 open at 4/h out and none in: a quarter hour
  run jq -c '.drain | [.out_per_h, .in_per_h, .epoch - '"$((T0 + 7200))"']' <<<"$output"
  assert_output '[4,0,900]'
}

@test "forecast --baseline freezes one labelled line with the queue, and a dead queue still forecasts" {
  row a lab/game-agent-1:1 0 2 > "$SNAP"; sample_at 0
  printf '#!/usr/bin/env bash\necho %s\necho %s\n' "'{\"state\":\"ready\",\"key\":\"x\"}'" "'{\"state\":\"unjudged\",\"key\":\"y\"}'" > "$SANDBOX/bin/queue-stub"
  chmod +x "$SANDBOX/bin/queue-stub"
  BENCH_QUEUE_CMD=queue-stub BENCH_NOW=$((T0 + 60)) run "$SUBJECT" forecast --baseline morning
  assert_success
  assert_line --partial 'queued after this: 2 board rows (1 ready to start), about 4 phases at the median 2 per plan'
  run jq -c '{label, open, queue: .queue.rows, n: (.schedule | length)}' "$FLEET_BENCH_DIR/forecasts.jsonl"
  assert_output '{"label":"morning","open":2,"queue":2,"n":1}'
  BENCH_QUEUE_CMD=false BENCH_NOW=$((T0 + 60)) run "$SUBJECT" forecast --queue
  assert_success
  assert_line --partial 'dispatch queue could not be read'
  refute_line --partial 'queued after this'
  run "$SUBJECT" forecast --baseline
  assert_failure 2
}

@test "forecast places queue items on the dispatch slots: a chain waits on its parent, a live session is not counted twice" {
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  iso() { date -u -d "@$1" +%Y-%m-%dT%H:%M:%SZ; }
  items_stub \
    '{"slug":"r0","project":"game","mode":"oneshot","state":"running","session":"game-agent-1","started":"'"$(iso "$T0")"'"}' \
    '{"slug":"r1","project":"game","mode":"oneshot","state":"running","session":"lab:game-agent-9","started":"'"$(iso "$T0")"'"}' \
    '{"slug":"q1","project":"game","mode":"oneshot","state":"queued","queued":"'"$(iso "$T0")"'"}' \
    '{"slug":"q2","project":"game","mode":"oneshot","state":"queued","after":"r1 q1","hold":"after r1 q1"}' \
    '{"slug":"q3","project":"game","mode":"oneshot","state":"queued","tags":"night","hold":"night (22:00-06:00)"}' \
    '{"slug":"q4","project":"game","mode":"oneshot","state":"queued","after":"gone","hold":"after gone"}' \
    '{"slug":"w1","project":"game","mode":"plan","state":"queued","tags":"ask:a1","hold":"ask:a1 (pending)"}' \
    '{"slug":"v1","project":"game","mode":"oneshot","state":"review","pr":"o/r#1"}' \
    '{"slug":"q5","project":"game","mode":"oneshot","state":"queued","after":"w1","hold":"after w1"}'
  # 3 slots: r0 (agent-1, already on the schedule, ends at its own ETA T0+1h) and r1 hold two,
  # so q1 starts now; q2 waits for both its parents, r1 and q1, even though a slot frees at T0+1h. 60 min a phase.
  BENCH_ITEMS_CMD=items-stub BENCH_NOW=$((T0 + 600)) run "$SUBJECT" forecast --json
  assert_success
  run jq -c '.items | {count, running, queued, review, waiting, on_schedule, phases, slots, finish: (.finish_p50 - '"$T0"'),
      rows: [.schedule[] | [.slug, .start - '"$T0"', .p50 - '"$T0"']], not: (.not_scheduled | map("\(.slug) \(.why)") | sort)}' <<<"$output"
  assert_output '{"count":9,"running":2,"queued":5,"review":1,"waiting":1,"on_schedule":1,"phases":3,"slots":3,"finish":7800,"rows":[["r1",0,3600],["q1",600,4200],["q2",4200,7800]],"not":["q3 held: night (22:00-06:00)","q4 after gone, which did not finish ok","q5 behind an item that is not scheduled","v1 on a PR","w1 waiting on you"]}'
  # 1 slot: r0 holds it to T0+1h, so q1 and q2 run one after the other behind it, and r1 too
  BENCH_QUEUE_SLOTS=1 BENCH_ITEMS_CMD=items-stub BENCH_NOW=$((T0 + 600)) run "$SUBJECT" forecast --json
  run jq -c '[.items.schedule[] | [.slug, .start - '"$T0"']]' <<<"$output"
  assert_output '[["r1",0],["q1",3600],["q2",7200]]'
  BENCH_ITEMS_CMD=items-stub BENCH_NOW=$((T0 + 600)) run "$SUBJECT" forecast
  assert_line --partial 'agent queue: 9 items (2 running, 5 queued, 1 on a PR, 1 waiting on you), 3 phases on 3 dispatch slots'
  assert_line --partial '(1 running already counted above)'
  assert_line --partial 'not scheduled: 5: '
  assert_line --partial 'queue:game  q2'
}

@test "forecast reads the slot count from the pace target dispatch published, never a conf number (ar-4200)" {
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  iso() { date -u -d "@$1" +%Y-%m-%dT%H:%M:%SZ; }
  items_stub \
    '{"slug":"q1","project":"game","mode":"oneshot","state":"queued","queued":"'"$(iso "$T0")"'"}' \
    '{"slug":"q2","project":"game","mode":"oneshot","state":"queued","queued":"'"$(iso "$T0")"'"}'
  # the accounts carry 2 now: the slots are the last pass's headroom target, from stats
  printf '#!/bin/sh\necho "{\\"room_max_live\\":2}"\n' > "$SANDBOX/bin/stats-stub"; chmod +x "$SANDBOX/bin/stats-stub"
  unset BENCH_QUEUE_SLOTS
  BENCH_DISPATCH_STATS_CMD=stats-stub BENCH_ITEMS_CMD=items-stub BENCH_NOW=$((T0 + 600)) run bash -c '"$0" forecast --json 2>/dev/null' "$SUBJECT"
  assert_success
  run jq -r '.items.slots' <<<"$output"
  assert_output 2
  # stats without a published headroom (stale or no pass): the count is unread, one slot, said out loud
  printf '#!/bin/sh\necho "{}"\n' > "$SANDBOX/bin/stats-stub"
  BENCH_DISPATCH_STATS_CMD=stats-stub BENCH_ITEMS_CMD=items-stub BENCH_NOW=$((T0 + 600)) run "$SUBJECT" forecast
  assert_success
  assert_line --partial "the dispatcher's slot count is unread, zero or stale"
  # a zero target and a failing stats read the same: one slot, said out loud
  printf '#!/bin/sh\necho "{\\"room_max_live\\":0}"\n' > "$SANDBOX/bin/stats-stub"
  BENCH_DISPATCH_STATS_CMD=stats-stub BENCH_ITEMS_CMD=items-stub BENCH_NOW=$((T0 + 600)) run "$SUBJECT" forecast
  assert_line --partial "the dispatcher's slot count is unread, zero or stale"
  BENCH_DISPATCH_STATS_CMD=false BENCH_ITEMS_CMD=items-stub BENCH_NOW=$((T0 + 600)) run "$SUBJECT" forecast
  assert_line --partial "the dispatcher's slot count is unread, zero or stale"
}

@test "forecast counts a plan item by its plan's open phases, and an unreadable queue leaves the items out" {
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  printf '## Phases\n\n- [x] one\n- [ ] two\n- [ ] three\n' > "$SANDBOX/plan-q.md"
  items_stub '{"slug":"p1","project":"game","mode":"plan","state":"queued","plan":"'"$SANDBOX/plan-q.md"'"}'
  BENCH_ITEMS_CMD=items-stub BENCH_NOW=$((T0 + 600)) run "$SUBJECT" forecast --json
  run jq -c '.items | {phases, finish: (.finish_p50 - '"$T0"')}' <<<"$output"
  assert_output '{"phases":2,"finish":7800}'
  # the same plan expanded by agent-queue add --plan: each item counts its own phases, not the plan's open ones
  items_stub '{"slug":"x2","project":"game","mode":"oneshot","state":"queued","plan":"'"$SANDBOX/plan-q.md"'","phases":"2"}' \
    '{"slug":"x3","project":"game","mode":"oneshot","state":"queued","plan":"'"$SANDBOX/plan-q.md"'","phases":"3","after":"x2","hold":"after x2"}'
  BENCH_ITEMS_CMD=items-stub BENCH_NOW=$((T0 + 600)) run "$SUBJECT" forecast --json
  run jq -c '.items | {phases, finish: (.finish_p50 - '"$T0"')}' <<<"$output"
  assert_output '{"phases":2,"finish":7800}'
  # negative control: the same forecast with the queue unreadable has no items and says so
  BENCH_ITEMS_CMD=false BENCH_NOW=$((T0 + 600)) run "$SUBJECT" forecast
  assert_success
  assert_line --partial 'agent queue could not be read'
  assert_line --partial 'agent queue: unreadable'
  refute_line --partial 'queue:game'
}

@test "a queue past the 128 KB argument limit still freezes, and vs reads the baseline back" {
  row a lab/game-agent-1:1 0 2 > "$SNAP"; sample_at 0
  # 3000 rows of about 60 bytes: over MAX_ARG_STRLEN, which a jq --arg of the queue overflowed.
  printf '#!/usr/bin/env bash\nfor i in $(seq 3000); do printf %s "$i"; done\n' "'{\"state\":\"unjudged\",\"key\":\"row-%05d-padding-padding\"}\\n'" > "$SANDBOX/bin/queue-stub"
  chmod +x "$SANDBOX/bin/queue-stub"
  [ "$("$SANDBOX/bin/queue-stub" | wc -c)" -gt 131072 ]
  BENCH_QUEUE_CMD=queue-stub BENCH_NOW=$((T0 + 60)) run "$SUBJECT" forecast --baseline big
  assert_success
  assert_line --partial 'queued after this: 3000 board rows (0 ready to start)'
  BENCH_NOW=$((T0 + 120)) run "$SUBJECT" vs big
  assert_success
}

@test "vs compares a frozen forecast with what each session ticked, the scope added and the sessions started since" {
  { rowp a lab/game-agent-1:1 0 3 pa; rowp b lab/game-agent-2:1 0 2 pb; } > "$SNAP"; sample_at 0
  BENCH_NOW=$T0 "$SUBJECT" forecast --baseline m 2>/dev/null >/dev/null
  { rowp a lab/game-agent-1:1 1 4 pa; rowp b lab/game-agent-2:1 1 2 pb; } > "$SNAP"; sample_at 3600
  { rowp a lab/game-agent-1:1 1 4 pa; rowp b lab/game-agent-2:1 2 2 pb true; rowp c lab/game-agent-3:1 0 1 pc; } > "$SNAP"; sample_at 7200
  run env BENCH_NOW=$((T0 + 7800)) "$SUBJECT" vs m --json
  assert_success
  run jq -c '{expected, ticked, states, added, started_since, a: (.sessions[0] | [.state, .min, .next])}' <<<"$output"
  assert_output '{"expected":4,"ticked":3,"states":{"behind":1,"finished":1},"added":1,"started_since":1,"a":["behind",10,"phase 2"]}'
  run env BENCH_NOW=$((T0 + 7800)) "$SUBJECT" vs
  assert_line --partial 'ticked: 3 of the 4 phases expected by now'
  assert_line --partial 'game-agent-1:1: 1 of 2 expected, 10m past due on phase 2'
  run "$SUBJECT" vs nope
  assert_failure
}

@test "a baseline is scored once when its sessions are done, and at the horizon as a lower bound" {
  { rowp a lab/game-agent-1:1 0 3 pa; rowp b lab/game-agent-2:1 0 2 pb; } > "$SNAP"; sample_at 0
  BENCH_NOW=$T0 "$SUBJECT" forecast --baseline done 2>/dev/null >/dev/null
  rowp c lab/game-agent-3:1 0 5 pc > "$SNAP"; sample_at 60
  BENCH_NOW=$((T0 + 60)) "$SUBJECT" forecast --baseline open 2>/dev/null >/dev/null
  { rowp a lab/game-agent-1:1 2 3 pa; rowp b lab/game-agent-2:1 2 2 pb true; rowp c lab/game-agent-3:1 1 5 pc; } > "$SNAP"; sample_at 7200
  { rowp a lab/game-agent-1:1 3 3 pa true; rowp c lab/game-agent-3:1 2 5 pc; } > "$SNAP"
  BENCH_FORECAST_HORIZON_H=4 sample_at 9000
  # done: a and b were gone from the first sample after it (only c was sampled), so both ended then
  run jq -sc 'map({label, resolved_by, gone, actual_last: (.actual_last - '"$T0"'), ratio_p50})' "$FLEET_BENCH_DIR/forecast-scores.jsonl"
  assert_output '[{"label":"done","resolved_by":"all done","gone":2,"actual_last":60,"ratio_p50":0.01}]'
  BENCH_FORECAST_HORIZON_H=4 sample_at 9600
  BENCH_FORECAST_HORIZON_H=4 sample_at 14460
  run jq -sc 'map({label, resolved_by, bound, open})' "$FLEET_BENCH_DIR/forecast-scores.jsonl"
  assert_output '[{"label":"done","resolved_by":"all done","bound":"exact","open":0},{"label":"open","resolved_by":"horizon","bound":"lower","open":1}]'
  run "$SUBJECT" report
  assert_line --partial '2 baselines scored'
  assert_line --partial 'or more (1 still open)'
}

@test "a baseline frozen with no scheduled session is never scored and does not fail the sample" {
  rowp c lab/game-agent-3:1 0 5 pc > "$SNAP"; sample_at 0
  BENCH_NOW=$T0 "$SUBJECT" forecast --baseline real 2>/dev/null >/dev/null
  printf '%s\n' '{"label":"empty","made_epoch":'"$T0"',"last_p50":null,"last_slow":null,"drain":{"in_per_h":1,"epoch":null},"schedule":[]}' \
    '{"label":"legacy","made_epoch":'"$T0"',"last_p50":null,"last_slow":null,"drain":{"in_per_h":1,"epoch":null}}' >> "$FLEET_BENCH_DIR/forecasts.jsonl"
  BENCH_FORECAST_HORIZON_H=1 run sample_at 7200
  assert_success
  refute_output --partial 'cannot be subtracted'
  run outcome
  assert_output --partial WORKED
  # the baseline with a session is still scored; the two with none are not
  run jq -sr 'map(.label) | join(",")' "$FLEET_BENCH_DIR/forecast-scores.jsonl"
  assert_output real
}

@test "scorecard Forecast section carries the forecast and the newest baseline an hour or more old against since" {
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  { rowp a lab/game-agent-1:1 0 3 pa; rowp b lab/game-agent-2:1 0 2 pb; } > "$SNAP"; sample_at 0
  BENCH_NOW=$T0 "$SUBJECT" forecast --baseline daily-1 2>/dev/null >/dev/null
  { rowp a lab/game-agent-1:1 1 3 pa; rowp b lab/game-agent-2:1 1 2 pb; } > "$SNAP"; sample_at 3600
  BENCH_NOW=$((T0 + 3600)) "$SUBJECT" forecast --baseline fresh 2>/dev/null >/dev/null
  BENCH_NOW=$((T0 + 3660)) "$SUBJECT" scorecard
  run sed -n '/^## Forecast/,/^## Bottlenecks/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_line --regexp '^forecast .*: 2 sessions with a plan, 3 phases open$'
  assert_line --regexp '^- all done by: median '
  assert_line --regexp '^  - .* game-agent-1:1  phase 3$'
  # fresh is under an hour old, so the comparison is against daily-1
  assert_line --regexp '^vs baseline daily-1 '
  assert_line --partial '- ticked: 2 of the 2 phases expected by now'
}

# epics_fixture: one project, game, with a brief and two ideas; a plan for gm-1 with two open
# phases and a plan with no epic line; gm-1 open with a done row, a queued row, and a row two
# levels down; gm-9 open with nothing filed; gm-5 closed and verified; two rows with no epic.
# The roadmap is $RM, so a test can move it.
epics_fixture() {
  local d="$SANDBOX/lab/game"
  mkdir -p "$d/docs/briefs" "$SANDBOX/plans" "$SANDBOX/other"
  printf -- '- [ ] one idea\n- [ ] two\n  - [ ] a note under it\n' > "$d/ideas.md"
  printf '# Brief\n\nEpic: gm-1\n' > "$d/docs/briefs/b.md"
  printf 'epic: gm-1\n\n## Phases\n\n- [x] one\n- [ ] two\n- [ ] three\n' > "$SANDBOX/plans/p.md"
  printf '## Phases\n\n- [ ] only\n' > "$SANDBOX/other/loose.md"
  export BENCH_PROJECTS_CMD=projects-stub BENCH_ROADMAP_CMD=roadmap-stub BENCH_ALL_ITEMS_CMD=all-items-stub
  export PLAN_DIRS="$SANDBOX/plans" RM="$SANDBOX/roadmap.json"
  jq -cn --arg d "$d" '[{name: "game", profile: "lab", dir: $d}]' > "$SANDBOX/projects.json"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/projects.json" > "$SANDBOX/bin/projects-stub"
  printf '#!/usr/bin/env bash\n[ "$1 $2" = "game --json" ] && cat "%s"\n' "$RM" > "$SANDBOX/bin/roadmap-stub"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/all-items.jsonl" > "$SANDBOX/bin/all-items-stub"
  chmod +x "$SANDBOX/bin/projects-stub" "$SANDBOX/bin/roadmap-stub" "$SANDBOX/bin/all-items-stub"
  jq -cn --arg loose "$SANDBOX/other/loose.md" '
    {slug: "q1", project: "game", mode: "oneshot", state: "queued", row: "game:gm-3"},
    {slug: "d1", project: "game", mode: "oneshot", state: "done", row: "game:gm-2", pr: 101},
    {slug: "l1", project: "game", mode: "plan", state: "queued", plan: $loose, hold: "night (22:00-06:00)"}' > "$SANDBOX/all-items.jsonl"
  jq -n '[{version: "v1", epics: [
      {id: "gm-1", title: "Menus", system: "ui", version: "v1", open: 2, done: 2, open_weight: 2, done_weight: 2, verified: false, proof: ""},
      {id: "gm-9", title: "Nothing filed", version: "v1", open: 0, done: 0, open_weight: 0, done_weight: 0, verified: false, proof: ""}],
    closed_epics: [{id: "gm-5", title: "Shipped", version: "v1", open: 0, done: 1, open_weight: 0, done_weight: 1, verified: true, proof: "played it"}],
    rows: [
      {id: "gm-2", kind: "feat", title: "done row", parent: "gm-1", size: "s", weight: 1, state: "done", prs: ["101"]},
      {id: "gm-3", kind: "feat", title: "queued row", parent: "gm-1", size: "s", weight: 1, state: "open", prs: []},
      {id: "gm-13", kind: "feat", title: "a story", parent: "gm-1", size: "m", weight: 1, state: "done", prs: []},
      {id: "gm-4", kind: "feat", title: "under the story", parent: "gm-13", size: "s", weight: 1, state: "open", prs: []},
      {id: "gm-6", kind: "feat", title: "shipped row", parent: "gm-5", size: "s", weight: 1, state: "done", prs: ["90"]},
      {id: "gm-7", kind: "fix", title: "loose row", parent: "", size: "s", weight: 1, state: "open", prs: []},
      {id: "gm-15", kind: "decide", title: "pick one", parent: "", size: "s", weight: 1, state: "open", prs: []}]}]' > "$RM"
}

@test "epics joins each epic to its brief, plans, rows, items and PRs, derives its step and counts the flow" {
  epics_fixture
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json
  assert_success
  run jq -c '.projects[0] | {flow, unlinked: (.unlinked | .plans |= map(split("/") | last))}' <<<"$output"
  assert_output '{"flow":{"ideas":3,"briefs":1,"plans":1,"epics":3,"rows":5,"landed":0,"verified":1},"unlinked":{"rows":["gm-15","gm-7"],"plans":["loose.md"]}}'
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics | map({id, step, brief: (.brief != null), plans: (.plans | map({done, total, open, queued})),
      rows: (.rows | map(.id)), items: (.items | map("\(.slug) \(.row)")), prs}) | INDEX(.id) | [.["gm-1"], .["gm-9"].step, .["gm-5"].step]' <<<"$output"
  assert_output '[{"id":"gm-1","step":"rows","brief":true,"plans":[{"done":1,"total":3,"open":["two","three"],"queued":0}],"rows":["gm-13","gm-2","gm-3","gm-4"],"items":["d1 gm-2","q1 gm-3"],"prs":["101"]},"epic","verified"]'
  # The system groups epics on the project page; a roadmap from before it was carried reads empty.
  run jq -c '.projects[0].epics | INDEX(.id) | [.["gm-1"].system, .["gm-9"].system]' <<<"$(BENCH_NOW=$((T0 + 600)) "$SUBJECT" epics --json)"
  assert_output '["ui",""]'
}

@test "epics: a plan whose epic: line is removed is no longer joined to its epic (negative control for the join)" {
  epics_fixture
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json
  assert_success
  run jq -c '.projects[0] | [.flow.plans, (.epics | INDEX(.id) | .["gm-1"].plans | length)]' <<<"$output"
  assert_output '[1,1]'
  sed -i '/^epic: /d' "$SANDBOX/plans/p.md"
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json
  assert_success
  run jq -c '.projects[0] | [.flow.plans, (.epics | INDEX(.id) | .["gm-1"].plans | length)]' <<<"$output"
  assert_output '[0,0]'
}

@test "epics gives an open epic an ETA from its queued rows plus its unqueued work, and none to an epic with nothing filed" {
  epics_fixture
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  # q1 (gm-3) runs on a free slot to T0+1h; then the tail, the larger of 1 unqueued leaf (gm-4)
  # and 2 plan phases no item carries, runs one after the other at 60 min a phase: T0+3h
  BENCH_NOW=$T0 run "$SUBJECT" epics --json
  run jq -c --argjson t "$T0" '.projects[0].epics | INDEX(.id) | [(.["gm-1"].eta | .p50 -= $t | .slow -= $t), .["gm-9"].eta, .["gm-9"].no_eta, .["gm-5"].eta]' <<<"$output"
  assert_output '[{"p50":10800,"slow":10800,"basis":"queue+pace(default)","scheduled":1,"unscheduled":2,"factor":null,"cal_p50":null},null,"no rows or plan phases filed",null]'
  # the plan's phases queued as an item: only the 1 unqueued leaf is left after the queue
  jq -c --arg p "$SANDBOX/plans/p.md" 'select(.slug == "l1") |= {slug: "p1", project: "game", mode: "oneshot", state: "queued", plan: $p, phases: "2"}' \
    "$SANDBOX/all-items.jsonl" > "$SANDBOX/x" && mv "$SANDBOX/x" "$SANDBOX/all-items.jsonl"
  BENCH_NOW=$T0 run "$SUBJECT" epics
  assert_success
  assert_line --partial 'game  ideas 3 | briefs 1 | plans 1 | epics 3 | rows 5 | landed 0 | verified 1'
  assert_line --regexp '^  gm-1  Menus  \[rows\]  2/4  ETA .* queue\+pace\(default\)'
  assert_line --partial 'gm-9  Nothing filed  [epic]  0/0  no ETA: no rows or plan phases filed'
  assert_line --partial '2 open rows with no epic'
  BENCH_NOW=$T0 run "$SUBJECT" epics --json
  run jq -c --argjson t "$T0" '.projects[0].epics[0].eta | [.p50 - $t, .unscheduled]' <<<"$output"
  assert_output '[7200,1]'
}

@test "epics counts a plan's queued items by its plan: name and by its path in a task, each item once (ar-10008)" {
  epics_fixture
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  jq -cn --arg p "$SANDBOX/plans/p.md" '
    {slug: "n1", project: "game", mode: "plan", state: "queued", plan: $p, task: "phase two of \($p)"},
    {slug: "n2", project: "game", mode: "oneshot", state: "queued", task: "phase 3 of the plan ~/x/plans/p.md"},
    {slug: "n3", project: "game", mode: "oneshot", state: "done", plan: $p},
    {slug: "n4", project: "game", mode: "oneshot", state: "queued", task: "see ~/x/plans/xp.md and p.md"}' >> "$SANDBOX/all-items.jsonl"
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json
  assert_success
  run jq -c '.projects[0].epics | INDEX(.id) | .["gm-1"].plans | map(.queued)' <<<"$output"
  assert_output '[2]'
}

@test "epics leaves out a project whose roadmap read is cut off and keeps the others (ar-10008)" {
  epics_fixture
  jq -cn --arg d "$SANDBOX/lab/game" '[{name: "game", profile: "lab", dir: $d}, {name: "other", profile: "lab", dir: $d}]' > "$SANDBOX/projects.json"
  printf '#!/usr/bin/env bash\ncase "$1" in game) cat "%s" ;; other) printf "[{\\"id\\":\\"x\\"" ;; esac\n' "$RM" > "$SANDBOX/bin/roadmap-stub"
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  BENCH_NOW=$((T0 + 600)) run --separate-stderr "$SUBJECT" epics --json
  assert_success
  run jq -c '[.projects[] | {project, epics: (.epics | length)}]' <<<"$output"
  assert_output '[{"project":"game","epics":3}]'
  [[ "$stderr" == *"epics: no roadmap for other"* ]]
}

@test "forecast_items - lets go of the queue read's lock before it writes, so a reader of the same read beside it never waits on it for good (ar-10008)" {
  epics_fixture
  # 6000 open items of 300 bytes, 2 MB: a pipe and jq held 0.34 MB and not 0.7 MB on the workstation. The reader takes the first line, so the
  # writer is under way, then reads the queue through bench_read, as forecast_iphases does beside the forecast's items
  jq -cn --arg pad "$(printf '%0300d' 0)" 'range(6000) | {slug: "b\(.)", project: "game", mode: "oneshot", state: "queued", task: $pad}' >> "$SANDBOX/all-items.jsonl"
  run timeout 60 bash -c 'source "$1"
    side() { forecast_items - | { IFS= read -r _; bench_read $BENCH_ALL_ITEMS_CMD | wc -l; wc -l; }; }
    with_reads side' items "$SUBJECT_SRC"
  assert_success
  assert_output $'6003\n6001'
}

@test "epics --project reads only that project's roadmap, and a project not listed fails naming it" {
  epics_fixture
  jq -cn --arg d "$SANDBOX/lab/game" '[{name: "game", profile: "lab", dir: $d}, {name: "other", profile: "lab", dir: $d}]' > "$SANDBOX/projects.json"
  printf '#!/usr/bin/env bash\necho "$1" >> "%s"\n[ "$1 $2" = "game --json" ] && cat "%s"\n' "$SANDBOX/roadmap.calls" "$RM" > "$SANDBOX/bin/roadmap-stub"
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  : > "$SANDBOX/roadmap.calls"
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json --project game
  assert_success
  run jq -c '[.projects[] | {project, epics: (.epics | length)}]' <<<"$output"
  assert_output '[{"project":"game","epics":3}]'
  run cat "$SANDBOX/roadmap.calls"
  assert_output 'game'
  # negative control: with no --project every listed project's roadmap is read
  : > "$SANDBOX/roadmap.calls"
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json
  run cat "$SANDBOX/roadmap.calls"
  assert_output $'game\nother'
  # the stats read is asked for the one project too (ar-9942); a notes that filters (the stub) and one that ignores the name give its row alike
  printf '#!/usr/bin/env bash\necho "$*" >> "%s"\n[ -z "$1" ] && cat "%s" || jq -c --arg n "$1" "map(select(.name == \$n))" "%s"\n' \
    "$SANDBOX/projects.calls" "$SANDBOX/projects.json" "$SANDBOX/projects.json" > "$SANDBOX/bin/projects-stub"
  : > "$SANDBOX/projects.calls"
  BENCH_NOW=$((T0 + 600)) run bash -c '"$0" epics --json --project game 2>/dev/null' "$SUBJECT"
  assert_success
  one=$(jq -cS '.projects[0] | del(.eta_made, .made_at)' <<<"$output")
  run cat "$SANDBOX/projects.calls"
  assert_output 'game'
  BENCH_NOW=$((T0 + 600)) run bash -c '"$0" epics --json 2>/dev/null' "$SUBJECT"
  assert_equal "$one" "$(jq -cS '.projects[] | select(.project == "game") | del(.eta_made, .made_at)' <<<"$output")"
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json --project nosuch
  assert_failure
  assert_output --partial 'no project nosuch: not listed, or its roadmap could not be read'
}

@test "epics reads the queue and the dispatcher's stats once beside its other reads, and its forecast skips only the drain (ar-1140)" {
  epics_fixture
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  printf '#!/usr/bin/env bash\necho q >> "%s"\ncat "%s"\n' "$SANDBOX/calls" "$SANDBOX/all-items.jsonl" > "$SANDBOX/bin/all-items-stub"
  printf '#!/bin/sh\necho s >> "%s"\necho "{\\"room_max_live\\":1}"\n' "$SANDBOX/calls" > "$SANDBOX/bin/stats-stub"
  chmod +x "$SANDBOX/bin/all-items-stub" "$SANDBOX/bin/stats-stub"
  unset BENCH_QUEUE_SLOTS
  : > "$SANDBOX/calls"
  BENCH_DISPATCH_STATS_CMD=stats-stub BENCH_NOW=$T0 run "$SUBJECT" epics --json --project game
  assert_success
  # the ETA is the one the serial read gave (the ETA test above): q1 on its slot, then the tail
  run jq -c --argjson t "$T0" '.projects[0].epics[0].eta | [.p50 - $t, .basis]' <<<"$output"
  assert_output '[10800,"queue+pace(default)"]'
  run sort "$SANDBOX/calls"
  assert_output $'q\ns'
  # the items mode drops the drain and nothing else: .items is the same as the full forecast's
  run bash -c '. "$1"; export BENCH_QUEUE_SLOTS=1; i=$(all-items-stub | jq -c "select(.state != \"done\")")
    full=$(forecast_json "$2" "" "$i"); part=$(forecast_json "$2" "" "$i" items)
    jq -e .drain <<<"$full" >/dev/null && jq -e ".drain == null" <<<"$part" >/dev/null && [ "$(jq -cS .items <<<"$full")" = "$(jq -cS .items <<<"$part")" ] && echo same' _ "$SUBJECT_SRC" "$T0"
  assert_output same
  # a queue that cannot be read is said (pipefail carries its status), not read as an empty queue
  BENCH_ALL_ITEMS_CMD=false BENCH_DISPATCH_STATS_CMD=stats-stub BENCH_NOW=$T0 run "$SUBJECT" epics --json --project game
  assert_line --partial 'epics: the agent queue could not be read'
}

@test "epics runs a failing stats read once a call, not once per section, and answers as stats with no target (ar-9142)" {
  epics_fixture
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  printf '#!/bin/sh\necho s >> "%s"\necho "{\\"room_max_live\\":5}"\nexit 124\n' "$SANDBOX/calls" > "$SANDBOX/bin/stats-fail"
  printf '#!/bin/sh\necho "{}"\n' > "$SANDBOX/bin/stats-none"
  chmod +x "$SANDBOX/bin/stats-fail" "$SANDBOX/bin/stats-none"
  unset BENCH_QUEUE_SLOTS
  : > "$SANDBOX/calls"
  BENCH_DISPATCH_STATS_CMD=stats-fail BENCH_NOW=$T0 run bash -c '"$0" epics --json --project game 2>/dev/null' "$SUBJECT"
  assert_success
  failed=$output
  run cat "$SANDBOX/calls"
  assert_output 's'
  # the next call is a new read scope, so it asks again: one more call, not two
  BENCH_DISPATCH_STATS_CMD=stats-fail BENCH_NOW=$T0 run bash -c '"$0" epics --json --project game 2>/dev/null' "$SUBJECT"
  run cat "$SANDBOX/calls"
  assert_output $'s\ns'
  # the failure reads as an unknown slot count, even the 5 it printed before it died, the same JSON a stats read with no published target gives
  BENCH_DISPATCH_STATS_CMD=stats-none BENCH_NOW=$T0 run bash -c '"$0" epics --json --project game 2>/dev/null' "$SUBJECT"
  assert_success
  assert_equal "$failed" "$output"
}

@test "progress_pace keeps each session's first row and each move of its phases, and a row it cannot split whole (ar-1737)" {
  mkdir -p "$FLEET_BENCH_DIR"
  r() { jq -cn --arg s "$1" --argjson e "$2" --argjson d "$3" --argjson t "$4" --arg p "$5" \
      '{epoch: $e, session_id: $s, project: "game", phases_done: $d, phases_total: $t, finished: false, plan_file: $p}'; }
  { r a 60 0 4 pa; r a 120 0 4 pa; r b 120 1 3 pb; r a 180 1 4 pa; r a 240 1 4 pa; r b 240 1 3 pb; r c 300 1 4 pc; r c 360 1 5 pc
    echo '{"epoch": 400, "session_id": "x", "project": "game", "phases_done": 2}'
    r a 600 2 4 pa; r a 1200 3 4 pa; r a 1300 3 4 pa; } > "$FLEET_BENCH_DIR/progress.jsonl"
  run bash -c '. "$1"; progress_pace | jq -r "[.epoch, .session_id] | @tsv" | tr "\t\n" " "' _ "$SUBJECT_SRC"
  # each session's first row, each move of done or total (a:180, c:360, a:600, a:1200), and the odd row whole;
  # the rows that repeat the one before (a:120, a:240, b:240, a:1300) are left out
  assert_output "60 a 120 b 180 a 300 c 360 c 400 x 600 a 1200 a "
  # the pace and plan size are the full history's: the same forecast items from the pace rows and from every row
  run bash -c '. "$1"; export BENCH_QUEUE_SLOTS=1 BENCH_BASIS_MIN_N=2; i=$(printf "%s\n" "{\"slug\":\"q1\",\"project\":\"game\",\"state\":\"queued\",\"mode\":\"plan\"}")
    a=$(forecast_json 100 "" "$i" items | jq -cS .items)
    progress_pace() { cat "$PROGRESS"; }
    b=$(forecast_json 100 "" "$i" items | jq -cS .items)
    jq -e ".pace.fleet.basis | test(\"fleet-median\")" <<<"$a" >/dev/null && [ "$a" = "$b" ] && echo same' _ "$SUBJECT_SRC"
  assert_output same
}

@test "progress_pace keeps a sealed segment's compaction and reads it again as it is, a boundary repeat dropped as one pass drops it (ar-9942)" {
  mkdir -p "$FLEET_BENCH_DIR/progress.d"
  r() { jq -cn --arg s "$1" --argjson e "$2" --argjson d "$3" '{epoch: $e, session_id: $s, project: "game", phases_done: $d, phases_total: 4, finished: false, plan_file: "pa"}'; }
  { r a 60 0; r a 120 0; r a 180 1; } > "$FLEET_BENCH_DIR/progress.d/0001.jsonl"
  { r a 240 1; r a 300 2; r b 310 0; } > "$FLEET_BENCH_DIR/progress.jsonl"
  export BENCH_PACE_CACHE="$SANDBOX/pace-cache"
  run bash -c '. "$1"; progress_pace | jq -r "[.epoch, .session_id] | @tsv" | tr "\t\n" " "' _ "$SUBJECT_SRC"
  # a:240 repeats a:180's phases across the segment boundary
  assert_output "60 a 180 a 300 a 310 b "
  run bash -c 'ls "$1"' _ "$BENCH_PACE_CACHE"
  assert_output --regexp '^0001\.jsonl\.[0-9]+$'
  # a hit is read from the cache, not the segment: the segment's rows are gone from the log but the cache still gives them
  cached=$(ls "$BENCH_PACE_CACHE"/*) && printf '%s\n' "$(r z 5 0)" > "$cached"
  run bash -c '. "$1"; progress_pace | jq -r ".session_id" | tr "\n" " "' _ "$SUBJECT_SRC"
  assert_output "z a a b "
  # a segment that changed size is a new key, so the stale cache is not read
  r a 400 3 >> "$FLEET_BENCH_DIR/progress.d/0001.jsonl"
  run bash -c '. "$1"; progress_pace | jq -r ".epoch" | tr "\n" " "' _ "$SUBJECT_SRC"
  assert_output "60 180 400 240 300 310 "
}

@test "epic_plans reads a store once however many PLAN_DIRS reach it, and a store nested inside another by a link or a dir, but still reads _archive/_live (ar-9942)" {
  mkdir -p "$SANDBOX/agent/_live" "$SANDBOX/agent/_archive/_live" "$SANDBOX/agent/proj"
  printf 'epic: gm-1\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/agent/_live/a.md"
  printf 'epic: gm-2\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/agent/_archive/_live/old.md"
  printf 'epic: gm-3\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/agent/proj/p.md"
  ln -s "$SANDBOX/agent/_live" "$SANDBOX/claude-plans"
  ln -s "$SANDBOX/agent/_live" "$SANDBOX/agent/proj/live"
  run bash -c '. "$1"; PLAN_DIRS="$2/claude-plans:$2/agent" epic_plans | jq -r "[.file | sub(\".*/\"; \"\")] | .[]" | sort | tr "\n" " "' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output "a.md old.md p.md "
  # two finds, not three: the linked dir is the store, and the dir that holds it prunes it by its path
  run bash -c '. "$1"; log="$2/finds"; find() { echo "$*" >> "$log"; command find "$@"; }; PLAN_DIRS="$2/claude-plans:$2/agent/_live:$2/agent" epic_plans >/dev/null; wc -l < "$2/finds"; grep -c -- "-prune" "$2/finds"' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output $'2\n1'
  # the holding store first: the linked dir inside it is already read, so one find
  rm -f "$SANDBOX/finds"
  run bash -c '. "$1"; log="$2/finds"; find() { echo "$*" >> "$log"; command find "$@"; }; PLAN_DIRS="$2/agent:$2/claude-plans" epic_plans >/dev/null; wc -l < "$2/finds"' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output 1
}

@test "epic_plans reads every plan in one pass of each parser, in file order: the first file of a name wins, a plan with no epic is skipped, a superseded plan lists its open phases as deferred (ar-7871)" {
  mkdir -p "$SANDBOX/p1" "$SANDBOX/p2"
  for i in 1 2 3 4 5 6 7; do printf '# plan %s\n\nepic: gm-%s\n\n## Phases\n\n- [x] P1 one\n- [ ] P2 two\n' "$i" "$i" > "$SANDBOX/p1/plan$i.md"; done
  printf '# loose\n\nepic:\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/p1/loose.md"
  printf '# old\n\nSuperseded by plan1.md\n\nepic: gm-9\n\n## Phases\n\n- [x] one\n- [ ] 1b. sub\n- [ ] two\n' > "$SANDBOX/p1/old.md"
  printf '# none\n\nepic: gm-10\n' > "$SANDBOX/p1/zero.md"
  printf '# dup\n\nepic: gm-99\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/p2/plan3.md"
  printf '# extra\n\nepic: gm-8\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/p2/extra.md"
  run bash -c '. "$1"; PLAN_DIRS="$2/p1:$2/p2" epic_plans | jq -r "[.epic, (.phases | map(.state) | join(\"\"))] | @tsv" | tr "\t\n" " "' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output "gm-9 donedeferreddeferred gm-1 doneopen gm-2 doneopen gm-3 doneopen gm-4 doneopen gm-5 doneopen gm-6 doneopen gm-7 doneopen gm-10  gm-8 open "
  # each plan's line is the one the single-plan readers give: plan_epic, and plan_phase_list (its n numbering too)
  run bash -c '. "$1"; PLAN_DIRS="$2/p1:$2/p2" epic_plans | while IFS= read -r l; do f=$(jq -r .file <<<"$l")
      [ "$(jq -c "[.epic, .phases]" <<<"$l")" = "$(jq -cn --arg e "$(plan_epic "$f")" --argjson p "$(plan_phase_list "$f")" "[\$e, \$p]")" ] || echo "differs: $f"; done; echo checked' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output checked
}

@test "plan_epic_verdicts reads the record once for many plans and gives each the verdict plan_epic_verdict gives it alone (ar-7871)" {
  mkdir -p "$SANDBOX/bin" "$SANDBOX/p"
  for n in a b c d; do printf '# %s\n\nepic: new epic(ui): thing %s\n' "$n" "$n" > "$SANDBOX/p/$n.md"; done
  printf '# e\n\nepic: gm-1\n' > "$SANDBOX/p/e.md"
  { echo '{"action":"dup","id":"gm-5","text":"epic(ui): thing a #plan/a"}'
    echo '{"action":"added","lane":"agent","id":"gm-6","text":"epic(ui): thing b #plan/b"}'
    echo '{"action":"dropped","text":"epic(ui): thing b #plan/b","why":"not one"}'
    echo '{"action":"filed","text":"epic(ui): thing c #plan/c"}'
    echo '{"action":"dup","id":"gm-7","text":"epic(ui): thing #plan/cc"}'; } > "$SANDBOX/trace"
  printf '#!/bin/sh\necho "$*" >> "%s/calls"\n[ "$1" = board ] && { cat "%s/board" 2>/dev/null; exit 0; }\ncat "%s/trace"\n' "$SANDBOX" "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run bash -c 'PATH="$2/bin:$PATH"; . "$1"; cd "$2/p"; plan_epic_verdicts a.md b.md c.md d.md e.md; for f in a b c d e; do plan_epic_verdict $f.md; done' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output $'a.md\tepic gm-5\nb.md\tdropped not one\nc.md\tpending\nd.md\tnone\nepic gm-5\ndropped not one\npending\nnone'
  # one read of the board's epics and one trace of the shared prefix for the batch (the epics alone: the whole feed
  # was 1.7 s on hp-victus, ar-9144), then each plan alone reads the board and traces its own tag (e has no proposal)
  run cat "$SANDBOX/calls"
  assert_output $'board --json --epics\nlog --trace #plan/ --json\nboard --json --epics\nlog --trace #plan/a --json\nboard --json --epics\nlog --trace #plan/b --json\nboard --json --epics\nlog --trace #plan/c --json\nboard --json --epics\nlog --trace #plan/d --json'
  # --log takes a record read the caller started: no read of its own, and a file that is not there is an unreadable record (ar-9942)
  : > "$SANDBOX/calls"
  run bash -c 'PATH="$2/bin:$PATH"; . "$1"; cd "$2/p"; plan_epic_verdicts --board /dev/null --log "$2/trace" a.md b.md c.md d.md; plan_epic_verdicts --board /dev/null --log "$2/none" a.md' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output $'a.md\tepic gm-5\nb.md\tdropped not one\nc.md\tpending\nd.md\tnone\na.md\tunknown'
  run cat "$SANDBOX/calls"
  assert_output ''
  # an epic the board names on a was: line settles its plan with no log read, whatever the log says (ar-8334): the
  # board is synced, the log is the triaging machine's alone; a row that is no epic names nothing
  jq -n '{rows: [{id: "gm-8", type: "epic", state: "open", text: "epic(ui): thing", details: ["was: epic(ui): thing c #plan/c"]},
                 {id: "gm-7", type: "epic", state: "open", text: null},
                 {id: "gm-9", type: "fix", state: "open", text: "fix(ui): x", details: ["was: epic(ui): thing d #plan/d"]}], done: []}' > "$SANDBOX/board"
  : > "$SANDBOX/calls"
  run bash -c 'PATH="$2/bin:$PATH"; . "$1"; cd "$2/p"; plan_epic_verdicts c.md d.md; plan_epic_verdicts c.md' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output $'c.md\tepic gm-8\nd.md\tnone\nc.md\tepic gm-8'
  run cat "$SANDBOX/calls"
  assert_output $'board --json --epics\nlog --trace #plan/d --json\nboard --json --epics'
  rm "$SANDBOX/board"
  # a record that cannot be read is unknown for every plan, one with no match none
  printf '#!/bin/sh\necho "notes: index locked" >&2; exit 2\n' > "$SANDBOX/bin/notes"
  run bash -c 'PATH="$2/bin:$PATH"; . "$1"; cd "$2/p"; plan_epic_verdicts a.md b.md' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output $'a.md\tunknown\nb.md\tunknown'
  printf '#!/bin/sh\nexit 0\n' > "$SANDBOX/bin/notes"   # --json with no event: an empty stream
  run bash -c 'PATH="$2/bin:$PATH"; . "$1"; cd "$2/p"; plan_epic_verdicts a.md b.md' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output $'a.md\tnone\nb.md\tnone'
  # a store where no plan names its epic still reads each filed proposal (an empty id list once hid them all)
  printf '#!/bin/sh\ncat "%s/trace"\n' "$SANDBOX" > "$SANDBOX/bin/notes"
  rm "$SANDBOX/p/e.md"
  run bash -c 'PATH="$2/bin:$PATH"; . "$1"; PLAN_DIRS="$2/p" epic_plans | jq -r "[(.file | split(\"/\") | last), .epic] | @tsv"' _ "$SUBJECT_SRC" "$SANDBOX"
  assert_output $'a.md\tgm-5'
}

@test "live_now is latest_live without the phase history, read from the newest sample's file alone, a sealed one included (ar-7871)" {
  mkdir -p "$FLEET_BENCH_DIR/progress.d"
  r() { jq -cn --arg s "$1" --argjson e "$2" --argjson d "$3" '{epoch: $e, session_id: $s, target: $s, project: "game", phases_done: $d, phases_total: 4, finished: false}'; }
  { r a 1700000060 0; r b 1700000060 1; } > "$FLEET_BENCH_DIR/progress.d/1700000060.jsonl"
  { r a 1700000120 1; r b 1700000120 1; } > "$FLEET_BENCH_DIR/progress.d/1700000120.jsonl"
  { r a 1700000180 2; r b 1700000180 1; } > "$FLEET_BENCH_DIR/progress.jsonl"
  jq -cn '{session_id: "a", made_epoch: 1700000100, eta_epoch: 1700000150, phases_done: 1, phases_total: 4}' > "$FLEET_BENCH_DIR/estimates.jsonl"
  run bash -c '. "$1"; a=$(latest_live | jq -c "del(.phase_since_epoch, .phase_active_base)"); b=$(live_now)
    [ -n "$b" ] && [ "$a" = "$b" ] && jq -r "[.session_id, .epoch, .late_min] | @tsv" <<<"$b" | tr "\t\n" " "' _ "$SUBJECT_SRC"
  assert_output "a 1700000180 0 b 1700000180  "
  # the live file just sealed and empty: the newest segment holds the newest sample
  mv "$FLEET_BENCH_DIR/progress.jsonl" "$FLEET_BENCH_DIR/progress.d/1700000180.jsonl"; : > "$FLEET_BENCH_DIR/progress.jsonl"
  run bash -c '. "$1"; live_now | jq -r ".epoch" | sort -u' _ "$SUBJECT_SRC"
  assert_output 1700000180
}

@test "a sample freezes an epic's ETA when first seen and on a scope change, and scores it once when its rows land" {
  epics_fixture
  row a lab/game-agent-1:1 0 1 > "$SNAP"
  run sample_at 0
  assert_line --partial 'epics: 1 baselines frozen, 0 scored'
  B="$FLEET_BENCH_DIR/epic-baselines.jsonl"
  run jq -c --argjson t "$T0" '[.epic, .reason, .total, .p50 - $t, .basis]' "$B"
  assert_output '["gm-1","first seen",4,10800,"queue+pace(default)"]'
  # on track as frozen; a sample later q1 has waited 10 minutes, so the ETA slipped past the
  # slow end (no scored ratio yet, so slow is p50) and the same scope freezes nothing new
  BENCH_NOW=$T0 run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics[0] | [.baseline.reason, .baseline.n, .track]' <<<"$output"
  assert_output '["first seen",1,"on track"]'
  run sample_at 600
  assert_line --partial 'epics: 0 baselines frozen, 0 scored'
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics[0].track' <<<"$output"
  assert_output '"behind"'
  # a row added under gm-1 moves its total: a scope baseline, T0+1200 + 1h for q1 + 2 phases
  jq '.[0].epics[0].open = 3 | .[0].epics[0].open_weight = 3
      | .[0].rows += [{id: "gm-16", kind: "feat", title: "added", parent: "gm-1", size: "s", weight: 1, state: "open", prs: []}]' "$RM" > "$RM.x" && mv "$RM.x" "$RM"
  sample_at 1200
  run jq -sc --argjson t "$T0" 'map([.reason, .total, .p50 - $t])' "$B"
  assert_output '[["first seen",4,10800],["scope",5,12000]]'
  # every row lands at T0+2400: scored against the scope baseline, made at T0+1200
  jq '.[0].epics[0] |= (.open = 0 | .done = 5 | .open_weight = 0 | .done_weight = 5) | .[0].rows |= map(.state = "done")' "$RM" > "$RM.x" && mv "$RM.x" "$RM"
  run sample_at 2400
  assert_line --partial 'epics: 0 baselines frozen, 1 scored'
  S="$HOME/.agent/outcomes/game/epics/scores.jsonl"
  run jq -c --argjson t "$T0" '[.epic, .reason, .baselines, .landed_epoch - $t, .ratio, .error_min, .within_slow, .verdict, .prs]' "$S"
  assert_output '["gm-1","scope",2,2400,0.11,-160,true,"ahead",["101"]]'
  # scored once: the next sample owes nothing
  sample_at 3000
  run grep -c . "$S"
  assert_output 1
  BENCH_NOW=$((T0 + 3000)) run "$SUBJECT" epics
  assert_line --regexp '^  gm-1  Menus  \[landed\]  5/5  landed .*, ratio 0.11, ahead'
  assert_line --partial 'ETAs scored 1, median ratio 0.11, 1 on time'
  # the scorecard section: the project's score and the epic scored in the window
  run bash -c '. "$1"; scratch_open fleet-bench || exit 1; epics_section "$2"' _ "$SUBJECT_SRC" $((T0 + 3000))
  assert_line '- game: 1 scored, median ratio 0.11, 1 on time, 1 within the slow end, 0 open behind, 0 on track'
  assert_line --regexp '^  - game gm-1 Menus: landed .*, ratio 0.11, ahead$'
}

@test "an open epic past its frozen ETA reads behind, in epics and in the scorecard" {
  epics_fixture
  row a lab/game-agent-1:1 0 1 > "$SNAP"; sample_at 0
  BENCH_NOW=$((T0 + 4 * 3600)) run "$SUBJECT" epics --json
  run jq -c '.projects[0].epics[0].track' <<<"$output"
  assert_output '"behind"'
  run bash -c '. "$1"; scratch_open fleet-bench || exit 1; epics_section "$2"' _ "$SUBJECT_SRC" $((T0 + 4 * 3600))
  assert_line --partial '- game: 0 scored, 1 open behind, 0 on track'
  assert_line --regexp '^  - game gm-1 Menus: behind, frozen '
}

@test "negative control: with no roadmap epics fails and says so, and the sample still writes its rows" {
  epics_fixture
  export BENCH_ROADMAP_CMD=false
  row a lab/game-agent-1:1 0 1 > "$SNAP"
  run sample_at 0
  assert_success
  assert_line --partial 'epics: no roadmap for game'
  assert_line --partial 'epics: the step failed; nothing frozen or scored'
  [ -s "$FLEET_BENCH_DIR/progress.jsonl" ]
  [ ! -e "$FLEET_BENCH_DIR/epic-baselines.jsonl" ]
  BENCH_NOW=$T0 run "$SUBJECT" epics
  assert_failure
  assert_output --partial 'no project could be read'
}

@test "the release windows section scores the open window and quotes the last cut; a project with neither is left out" {
  export BENCH_PROJECTS_CMD=projects-stub
  jq -cn '[
    {name: "game", window: {version: "v0.4.1", opened: "2026-11-18", due: "2026-11-25", committed: 5, delivered: 2, open: 2, dropped: 1, interrupted: 1},
     last_window: {version: "v0.4.0", line: "committed 4, delivered 3, carried 1, dropped 0, interrupted 2; opened 2026-11-11, due 2026-11-18, cut 2026-11-18 (on time)"}},
    {name: "fresh", window: {version: "v0.1.0", opened: "2026-11-18", due: null, committed: 3, delivered: 0, open: 3, dropped: 0, interrupted: 0}, last_window: null},
    {name: "quiet", window: null, last_window: null}]' > "$SANDBOX/projects.json"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/projects.json" > "$SANDBOX/bin/projects-stub"
  chmod +x "$SANDBOX/bin/projects-stub"
  run bash -c '. "$1"; windows_section' _ "$SUBJECT_SRC"
  assert_success
  assert_line '- game v0.4.1 open since 2026-11-18, due 2026-11-25: committed 5, delivered 2, open 2, dropped 1, interrupted 1; last cut v0.4.0: committed 4, delivered 3, carried 1, dropped 0, interrupted 2; opened 2026-11-11, due 2026-11-18, cut 2026-11-18 (on time)'
  assert_line '- fresh v0.1.0 open since 2026-11-18: committed 3, delivered 0, open 3, dropped 0, interrupted 0'
  refute_line --partial 'quiet'
  # NEGATIVE CONTROL: unreadable projects say so instead of reading as no windows.
  BENCH_PROJECTS_CMD=false run bash -c '. "$1"; windows_section' _ "$SUBJECT_SRC"
  assert_success
  assert_line '- ? the projects could not be read (false)'
  refute_line --partial 'no project has a window snapshot yet'
}

@test "forecast reads a pointer stub's session through to the canonical plan's phase N (ar-2513)" {
  printf '## Phases\n\n- [x] one\n- [ ] two\n- [ ] three\n' > "$SANDBOX/canon.md"
  printf 'Phase 3 of %s\n' "$SANDBOX/canon.md" > "$SANDBOX/stub.md"
  { rowp a lab/game-agent-1:1 0 1 "$SANDBOX/stub.md"; } > "$SNAP"; sample_at 0
  run env BENCH_NOW=$((T0 + 600)) "$SUBJECT" forecast --json
  assert_success
  run jq -c '[.schedule[] | [.target, [.phases[].name]]]' <<<"$output"
  assert_output '[["lab/game-agent-1:1",["three"]]]'
}

# done_items <status> <mode> <seconds before T0>...: one done item a line, in the shape `agent-queue list --keys` prints
done_items() {
  local st=$1 mode=$2 s; shift 2
  for s in "$@"; do
    jq -nc --arg st "$st" --arg m "$mode" --arg f "$(date -u -d "@$((T0 - s))" +%FT%TZ)" '{status: $st, mode: $m, finished: $f, state: "done"}'
  done
}

throughput_items() {
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/done.jsonl" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  { done_items ok oneshot 1800 7200; done_items cancelled oneshot 600; done_items failed oneshot 900
    done_items ok job 1200; done_items ok oneshot 88200 -600; } > "$SANDBOX/done.jsonl"
}

@test "throughput --check: items closed ok in the 24h count against the bar; cancels, failures, jobs and closes outside it do not (ar-10067)" {
  throughput_items
  echo finished_items_day_min=3 >> "$KPI_THRESHOLDS"
  BENCH_NOW=$T0 run "$SUBJECT" throughput --check
  assert_failure 1
  assert_output --regexp '^finished 2 queue items ok in the 24h to .*, under the bar of 3 \(finished_items_day_min\)$'
  # NEGATIVE CONTROL: at the bar it passes.
  sed -i "s/^finished_items_day_min=.*/finished_items_day_min=2/" "$KPI_THRESHOLDS"
  BENCH_NOW=$T0 run "$SUBJECT" throughput --check
  assert_success
  assert_output --partial 'finished 2 queue items ok'
}

@test "throughput --check --to replays the 24h to that time: the stall of 2026-12-12 is read after the fact (ar-10067)" {
  throughput_items
  # to T0 - 1h: the close 2h before T0 and the one 24.5h before it are in, the 30 min one is not
  echo finished_items_day_min=3 >> "$KPI_THRESHOLDS"
  BENCH_NOW=$T0 run "$SUBJECT" throughput --check --to $((T0 - 3600))
  assert_failure 1
  assert_output --partial 'finished 2 queue items ok'
  BENCH_NOW=$T0 run "$SUBJECT" throughput --check --from $((T0 - 7200))
  assert_failure 2
}

@test "throughput --check: an unreadable done read or an unset bar is unknown (2), never a fall or a pass (ar-10067)" {
  echo finished_items_day_min=3 >> "$KPI_THRESHOLDS"
  BENCH_NOW=$T0 BENCH_DONE_ITEMS_CMD=false run "$SUBJECT" throughput --check
  assert_failure 2
  assert_output --partial 'unreadable: the agent queue'
  throughput_items
  : > "$KPI_THRESHOLDS"
  BENCH_NOW=$T0 run "$SUBJECT" throughput --check
  assert_failure 2
  assert_output --partial 'unreadable: no finished_items_day_min'
}
