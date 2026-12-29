#!/usr/bin/env bats
# fleet-bench throughput, flow and epics (the native verbs, bench/native/throughput_run.rs, bench/flow_verbs.rs and bench/native/epics_run.rs): merges per hour, phases in against out, each project's epics; the findings that read merges; plan-phases.sh's epic_plans.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 29 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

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

# live_merges: the platform clone and its sampled project; the PR store does not list its repo
live_merges() {
  unset BENCH_MERGES_TSV
  ss_answer prs.rc 3
  export BENCH_PROJECT_MAP="$SANDBOX/map.json"
  mkdir -p "$FLEET_BENCH_DIR"
  merge_repo "$SANDBOX/plat" $((T0 - 108000)) $((T0 - 1800))
  jq -n --arg p "$SANDBOX/plat" '{paths: {($p): "bnb-platform"}, trackers: {"bnb-platform": {names: ["platform"]}}}' > "$BENCH_PROJECT_MAP"
  printf '{"epoch":%s,"project":"platform","bucket":"WORKING"}\n' $((T0 - 600)) $((T0 - 118000)) > "$FLEET_BENCH_DIR/progress.jsonl"
}

@test "throughput: merges of a repo the PR store does not list come from git, reaching a repo through another spelling in the map" {
  live_merges
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_success
  assert_output --partial 'merges/h: platform 0.5'
}

@test "throughput: a PR counts at its merged_at, not at the older date of the commit its landing pushed (ar-11458)" {
  live_merges
  # Built at 11:14Z, merged at 22:14Z: the head's commit is 11 hours older than its merge.
  local built merged now sha
  built=$(date -ud '2026-12-22T11:14:48Z' +%s) merged=$(date -ud '2026-12-22T22:14:10Z' +%s) now=$(date -ud '2026-12-22T23:00:00Z' +%s)
  GIT_AUTHOR_DATE="$built +0000" GIT_COMMITTER_DATE="$built +0000" git -C "$SANDBOX/plat" -c user.name=t -c user.email=t@t commit -q --allow-empty -m queued
  git -C "$SANDBOX/plat" push -q origin HEAD:main
  sha=$(git -C "$SANDBOX/plat" rev-parse HEAD)
  printf '{"epoch":%s,"project":"platform","bucket":"WORKING"}\n' $((now - 600)) >> "$FLEET_BENCH_DIR/progress.jsonl"
  # NEGATIVE CONTROL: by commit date alone the hour reads no merge
  run "$SUBJECT" store merge-rows --until "$now" --since $((now - 3600))
  assert_success
  refute_output --partial platform
  ss_answer prs.rc 0
  ss_answer prs.out "[{\"base\":\"main\",\"merged_at\":\"2026-12-22T22:14:10Z\",\"merge_sha\":\"$sha\"}]"
  run "$SUBJECT" store merge-rows --until "$now" --since $((now - 3600))
  assert_success
  assert_output "platform	$merged"
}

@test "throughput: a push under a head whose commit is older than the window still counts (ar-11458)" {
  live_merges
  local old=$((T0 - 40000))
  GIT_AUTHOR_DATE="$old +0000" GIT_COMMITTER_DATE="$old +0000" git -C "$SANDBOX/plat" -c user.name=t -c user.email=t@t commit -q --allow-empty -m queued
  git -C "$SANDBOX/plat" push -q origin HEAD:main
  run "$SUBJECT" store merge-rows --until "$T0" --since $((T0 - 7200))
  assert_success
  assert_output "platform	$((T0 - 1800))"
}

@test "throughput: a PR store that cannot be read leaves the merges unread, never counted by commit date" {
  live_merges
  ss_answer prs.rc 1
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_line 'merges unread (no mapped repo, no clone here that fetches, or no PR store read): platform'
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
  assert_line 'merges unread (no mapped repo, no clone here that fetches, or no PR store read): platform'
}

@test "throughput: a readable repo keeps its merges/h beside an unmapped project's unread line (nc-56)" {
  live_merges
  printf '{"epoch":%s,"project":"unmapped","bucket":"WORKING"}\n' $((T0 - 600)) >> "$FLEET_BENCH_DIR/progress.jsonl"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_line 'merges/h: platform 0.5'
  assert_line 'merges unread (no mapped repo, no clone here that fetches, or no PR store read): unmapped'
}

@test "throughput: an unreadable project map is named as such, never as a project (nc-56)" {
  live_merges
  export BENCH_PROJECT_MAP="$SANDBOX/gone.json"
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  assert_line 'merges unread: the project map is unreadable'
}

@test "throughput: a progress log that cannot be read is !progress, never no merges" {
  unset BENCH_MERGES_TSV
  mkdir -p "$FLEET_BENCH_DIR"
  printf '{"epoch":%s,"project":"a"}\n{"epoch":\n' "$T0" > "$FLEET_BENCH_DIR/progress.jsonl"
  printf '{"paths":{}}\n' > "$SANDBOX/map.json"
  BENCH_PROJECT_MAP="$SANDBOX/map.json" run "$SUBJECT" store merge-rows --until "$T0"
  assert_success
  assert_line '!progress'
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

@test "findings: a repo that cannot be fetched reads no merges, and its old refs raise nothing" {
  live_merges
  git -C "$SANDBOX/plat" remote set-url origin "$SANDBOX/gone.git"
  BENCH_NOW=$T0 run_findings
  BENCH_NOW=$T0 run "$SUBJECT" findings --json
  refute_output --partial throughput-drop
  BENCH_NOW=$T0 run "$SUBJECT" throughput
  refute_output --partial 'platform 0.5'
}

@test "throughput: a worktree name the map lacks reads its repo by the <repo>-<slug> convention" {
  live_merges
  printf '{"epoch":%s,"project":"%s","bucket":"WORKING"}\n' $((T0 - 600)) platform-agent-40-b $((T0 - 600)) plat-x >> "$FLEET_BENCH_DIR/progress.jsonl"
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
  # negative control: with no --project every listed project's roadmap is read, several at once (bench/epic_projects.rs)
  : > "$SANDBOX/roadmap.calls"
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" epics --json
  run sort "$SANDBOX/roadmap.calls"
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

@test "epic_plans reads a store once however many PLAN_DIRS reach it, and a store nested inside another by a link or a dir, but still reads _archive/_live (ar-9942)" {
  mkdir -p "$SANDBOX/agent/_live" "$SANDBOX/agent/_archive/_live" "$SANDBOX/agent/proj"
  printf 'epic: gm-1\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/agent/_live/a.md"
  printf 'epic: gm-2\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/agent/_archive/_live/old.md"
  printf 'epic: gm-3\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/agent/proj/p.md"
  ln -s "$SANDBOX/agent/_live" "$SANDBOX/claude-plans"
  ln -s "$SANDBOX/agent/_live" "$SANDBOX/agent/proj/live"
  run bash -c '. "$1"; PLAN_DIRS="$2/claude-plans:$2/agent" epic_plans | jq -r "[.file | sub(\".*/\"; \"\")] | .[]" | sort | tr "\n" " "' _ "$PLAN_PHASES_LIB" "$SANDBOX"
  assert_output "a.md old.md p.md "
  # the walk's own cases (a store read once, a nested one pruned by its path) are crate tests: queue/epicplans.rs
}

@test "epic_plans reads every plan, in file order: the first file of a name wins, a plan with no epic is skipped, a superseded plan lists its open phases as deferred (ar-7871)" {
  mkdir -p "$SANDBOX/p1" "$SANDBOX/p2"
  for i in 1 2 3 4 5 6 7; do printf '# plan %s\n\nepic: gm-%s\n\n## Phases\n\n- [x] P1 one\n- [ ] P2 two\n' "$i" "$i" > "$SANDBOX/p1/plan$i.md"; done
  printf '# loose\n\nepic:\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/p1/loose.md"
  printf '# old\n\nSuperseded by plan1.md\n\nepic: gm-9\n\n## Phases\n\n- [x] one\n- [ ] 1b. sub\n- [ ] two\n' > "$SANDBOX/p1/old.md"
  printf '# none\n\nepic: gm-10\n' > "$SANDBOX/p1/zero.md"
  printf '# dup\n\nepic: gm-99\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/p2/plan3.md"
  printf '# extra\n\nepic: gm-8\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/p2/extra.md"
  run bash -c '. "$1"; PLAN_DIRS="$2/p1:$2/p2" epic_plans | jq -r "[.epic, (.phases | map(.state) | join(\"\"))] | @tsv" | tr "\t\n" " "' _ "$PLAN_PHASES_LIB" "$SANDBOX"
  assert_output "gm-9 donedeferreddeferred gm-1 doneopen gm-2 doneopen gm-3 doneopen gm-4 doneopen gm-5 doneopen gm-6 doneopen gm-7 doneopen gm-10  gm-8 open "
  # each plan's line is the one the single-plan readers give: plan_epic, and plan_phase_list (its n numbering too)
  run bash -c '. "$1"; PLAN_DIRS="$2/p1:$2/p2" epic_plans | while IFS= read -r l; do f=$(jq -r .file <<<"$l")
      [ "$(jq -c "[.epic, .phases]" <<<"$l")" = "$(jq -cn --arg e "$(plan_epic "$f")" --argjson p "$(plan_phase_list "$f")" "[\$e, \$p]")" ] || echo "differs: $f"; done; echo checked' _ "$PLAN_PHASES_LIB" "$SANDBOX"
  assert_output checked
}

@test "epic_plans reads an epic: new plan's epic from its filed proposal, a store where no plan names one included (ar-7871)" {
  # plan_epic_verdicts' cases are crate tests now (queue/planfile.rs); this is the bash end that reads them
  mkdir -p "$SANDBOX/bin" "$SANDBOX/p"
  for n in a b c d; do printf '# %s\n\nepic: new epic(ui): thing %s\n' "$n" "$n" > "$SANDBOX/p/$n.md"; done
  { echo '{"action":"dup","id":"gm-5","text":"epic(ui): thing a #plan/a"}'
    echo '{"action":"added","lane":"agent","id":"gm-6","text":"epic(ui): thing b #plan/b"}'
    echo '{"action":"dropped","text":"epic(ui): thing b #plan/b","why":"not one"}'; } > "$SANDBOX/trace"
  printf '#!/bin/sh\n[ "$1" = board ] && exit 0\ncat "%s/trace"\n' "$SANDBOX" > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  # an empty id list once hid every filed proposal
  run bash -c 'PATH="$2/bin:$PATH"; . "$1"; PLAN_DIRS="$2/p" epic_plans | jq -r "[(.file | split(\"/\") | last), .epic] | @tsv"' _ "$PLAN_PHASES_LIB" "$SANDBOX"
  assert_output $'a.md\tgm-5'
  run bash -c 'PATH="$2/bin:$PATH"; . "$1"; plan_epic "$2/p/a.md"; plan_epic_verdict "$2/p/b.md"' _ "$PLAN_PHASES_LIB" "$SANDBOX"
  assert_output $'gm-5\ndropped not one'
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

@test "negative control: with no roadmap epics fails and says so, and the sample, which reads no epic, still writes its rows" {
  epics_fixture
  export BENCH_ROADMAP_CMD=false
  row a lab/game-agent-1:1 0 1 > "$SNAP"
  run sample_at 0
  assert_success
  refute_output --partial 'epics:'
  [ -s "$FLEET_BENCH_DIR/progress.jsonl" ]
  BENCH_NOW=$T0 run "$SUBJECT" epics
  assert_failure
  assert_output --partial 'epics: no roadmap for game'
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

