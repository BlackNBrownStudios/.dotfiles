#!/usr/bin/env bats
# fleet-bench, the sampler pass (lib/sample.sh): progress lines, the .prom files, the estimate file, ETAs from measured phases, their scores and calibration.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 30 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "sample writes one progress line per live session, skips NIGHTLY, publishes WORKED" {
  { row a lab/game-agent-1:1 0 4; echo '{"session_id":"m","target":"game","bucket":"NIGHTLY"}'; } > "$SNAP"
  run sample_at 0
  assert_success
  run jq -r '[.session_id, .project, .phases_done] | @tsv' "$FLEET_BENCH_DIR/progress.jsonl"
  assert_output "$(printf 'a\tgame\t0')"
  run outcome
  assert_output --partial WORKED
}

@test "a session in freqtrade_trading_attempt-agent-1 is project trader: the row's project, not its name stripped" {
  jq -cn '{session_id:"f", target:"lab/freqtrade_trading_attempt-agent-1:1", project:"trader", bucket:"WORKING",
           phases_done:0, phases_total:2, finished:false}' > "$SNAP"
  run sample_at 0
  assert_success
  run jq -r '.project' "$FLEET_BENCH_DIR/progress.jsonl"
  assert_output trader
  # negative control: the old suffix strip would have read freqtrade_trading_attempt
  refute_output --partial freqtrade
}

@test "unreadable session rows write no progress line, still run the steps that need none, and publish BLOCKED with the reader's reason, exit 0" {
  printf '#!/usr/bin/env bash\necho "the state document is 6m old: check fleet-state.timer" >&2\nexit 1\n' > "$SANDBOX/bin/sessions-stub"
  run sample_at 0
  assert_success
  [ ! -e "$FLEET_BENCH_DIR/progress.jsonl" ]
  assert_output --partial "the session rows are unreadable (the state document is 6m old: check fleet-state.timer); no progress line written"
  refute_output --partial "no live session"
  # publish_window ran: it wrote the snapshot or said why it kept the last one
  [ -s "$PIPELINE_SNAPSHOT" ] || assert_output --partial "pipeline: the rollup failed"
  run outcome
  assert_output BLOCKED
  run tail -n 1 "$AGENTCTL_STATE_DIR/fleet-bench/activity.log"
  assert_output --partial "outcome=BLOCKED why: the session rows are unreadable: the state document is 6m old: check fleet-state.timer"
  # a reader that says stale (status 1) with no stderr is still BLOCKED, and says it was given no reason
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/sessions-stub"
  run sample_at 60
  assert_success
  assert_output --partial "the session rows are unreadable (no reason given)"
  run outcome
  assert_output BLOCKED
  # any other reader status (a crash, a fresh document jq could not parse) is no stale document: FAILED, exit 1
  printf '#!/usr/bin/env bash\necho "jq: error: truncated" >&2\nexit 5\n' > "$SANDBOX/bin/sessions-stub"
  run sample_at 120
  assert_failure
  run outcome
  assert_output FAILED
  run tail -n 1 "$AGENTCTL_STATE_DIR/fleet-bench/activity.log"
  assert_output --partial "outcome=FAILED why: the session rows step failed: jq: error: truncated"
}

@test "session rows the sampler's own step cannot parse publish FAILED with exit 1, not BLOCKED" {
  # the reader answered (exit 0) but its rows are not JSON: jq exits 2, which must not read as rc 2 (unreadable)
  printf '#!/usr/bin/env bash\necho "{not json"\n' > "$SANDBOX/bin/sessions-stub"
  run sample_at 0
  assert_failure
  [ ! -e "$FLEET_BENCH_DIR/progress.jsonl" ]
  run outcome
  assert_output FAILED
  run tail -n 1 "$AGENTCTL_STATE_DIR/fleet-bench/activity.log"
  assert_output --partial "outcome=FAILED why: the session rows step failed:"
}

@test "sample reads the session rows from the state document, and a stale or missing one is BLOCKED naming fleet-state.timer" {
  unset BENCH_SESSIONS_CMD
  export FLEET_STATE_FILE="$SANDBOX/state.json" FLEET_STATE_CONF="$SANDBOX/state.conf"
  echo FLEET_STATE_STALE_SECS=300 > "$FLEET_STATE_CONF"
  jq -n --argjson e "$T0" --argjson r "$(rowj 'labels: ["manual"]')" '{generated_epoch: $e, sessions: [$r]}' > "$FLEET_STATE_FILE"
  run sample_at 300
  assert_success
  assert_equal "$(jq -r '[.session_id, .held, .epoch] | @tsv' "$FLEET_BENCH_DIR/progress.jsonl")" "$(printf 'a	true	%s' $((T0 + 300)))"
  # one second past the bound: no rows are written, and the stale age and the timer are named
  run sample_at 301
  assert_success
  assert_output --partial "the state document is 5m old: check fleet-state.timer"
  assert_equal "$(wc -l < "$FLEET_BENCH_DIR/progress.jsonl")" 1
  run outcome
  assert_output BLOCKED
  # a conf without the number reads every document stale and names the conf
  echo '# no number' > "$FLEET_STATE_CONF"
  run sample_at 300
  assert_success
  assert_output --partial "FLEET_STATE_STALE_SECS is not set to a number in $FLEET_STATE_CONF"
  rm "$FLEET_STATE_FILE"
  run sample_at 0
  assert_success
  assert_output --partial "no state document at $FLEET_STATE_FILE"
  run outcome
  assert_output BLOCKED
}

@test "no live session is NOOP" {
  echo '{"session_id":"m","target":"game","bucket":"NIGHTLY"}' > "$SNAP"
  run sample_at 0
  assert_success
  run outcome
  assert_output --partial NOOP
}

# brow <session> <target> <bucket>: a live row in that bucket
brow() {
  printf '{"session_id":"%s","target":"%s","project":"%s","bucket":"%s","phases_done":1,"phases_total":4,"finished":false}\n' \
    "$1" "$2" "$(project_of_target "$2")" "$3"
}

@test "sample publishes the window per project to node_exporter as fleet_bench.prom" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  # a: 10 min waiting on the human, then 20 min stalled; b (another project) only working
  { brow a lab/game-agent-1:1 NEEDS; brow b hub/web:1 WORKING; } > "$SNAP"; sample_at 0
  { brow a lab/game-agent-1:1 STALLED; brow b hub/web:1 WORKING; } > "$SNAP"; sample_at 600
  { brow a lab/game-agent-1:1 WORKING; brow b hub/web:1 WORKING; } > "$SNAP"
  # two ETAs scored in the window for game; CI reds on a game PR, and on a PR whose session
  # was never sampled, which no project can claim
  printf '{"session_id":"s%s","project":"game","basis":"default","made_epoch":0,"done_epoch":%s,"error_min":0,"horizon_min":60,"ratio":%s}\n' \
    1 "$T0" 1.5 2 "$T0" 2.5 > "$FLEET_BENCH_DIR/scores.jsonl"
  printf '{"repo":"o/r","number":1,"session_id":"a","merged_epoch":%s,"ci_red":2}\n{"repo":"o/r","number":2,"session_id":"zz","merged_epoch":%s,"ci_red":7}\n' "$T0" "$T0" \
    > "$FLEET_BENCH_DIR/pr-ci.jsonl"
  # one KPI past its limit and one inside it, so the phone can name what is over
  printf '%s\n' ci_red_per_pr_max=1 runners_bad_max=2 > "$KPI_THRESHOLDS"
  run sample_at 1800
  assert_success
  run cat "$PROM_TEXTFILE_DIR/fleet_bench.prom"
  assert_output "$(cat <<'PROM'
# HELP agent_bench_waiting_hours Hours sessions sat in NEEDS over the last 24h.
# TYPE agent_bench_waiting_hours gauge
agent_bench_waiting_hours{project="game"} 0.17
agent_bench_waiting_hours{project="web"} 0
# HELP agent_bench_stalled_hours Hours sessions sat in STALLED over the last 24h.
# TYPE agent_bench_stalled_hours gauge
agent_bench_stalled_hours{project="game"} 0.33
agent_bench_stalled_hours{project="web"} 0
# HELP agent_bench_kpi The KPIs `fleet-bench kpi` prints, by window.
# TYPE agent_bench_kpi gauge
agent_bench_kpi{kpi="sessions",window="7d"} 0
agent_bench_kpi{kpi="sessions",window="28d"} 0
agent_bench_kpi{kpi="merged_prs",window="7d"} 2
agent_bench_kpi{kpi="merged_prs",window="28d"} 2
agent_bench_kpi{kpi="interrupts_per_day",window="7d"} 0
agent_bench_kpi{kpi="interrupts_per_day",window="28d"} 0
agent_bench_kpi{kpi="ci_red_per_pr",window="7d"} 4.5
agent_bench_kpi{kpi="ci_red_per_pr",window="28d"} 4.5
agent_bench_kpi{kpi="canary_runs",window="7d"} 0
agent_bench_kpi{kpi="canary_runs",window="28d"} 0
agent_bench_kpi{kpi="human_answered_per_day",window="7d"} 0
agent_bench_kpi{kpi="human_answered_per_day",window="28d"} 0
agent_bench_kpi{kpi="runners_bad",window="7d"} 0
agent_bench_kpi{kpi="failed_unexplained",window="7d"} 0
agent_bench_kpi{kpi="loop_dark",window="7d"} 0
agent_bench_kpi{kpi="ownerless_running",window="7d"} 0
agent_bench_kpi{kpi="plans_unqueued",window="7d"} 0
agent_bench_kpi{kpi="plan_rows_loose",window="7d"} 0
agent_bench_kpi{kpi="routes_unresolved",window="7d"} 0
agent_bench_kpi{kpi="reds_unfixed",window="7d"} 0
agent_bench_kpi{kpi="step_age_p90_queued",window="7d"} 0
agent_bench_kpi{kpi="step_age_p90_running",window="7d"} 0
agent_bench_kpi{kpi="step_age_p90_review",window="7d"} 0
agent_bench_kpi{kpi="step_age_p90_waiting",window="7d"} 0
# HELP agent_bench_kpi_limit Each KPI's threshold from kpi-thresholds.
# TYPE agent_bench_kpi_limit gauge
agent_bench_kpi_limit{kpi="ci_red_per_pr"} 1
agent_bench_kpi_limit{kpi="runners_bad"} 2
# HELP agent_bench_kpi_past 1 when a KPI is past its threshold, as fleet-bench judged it.
# TYPE agent_bench_kpi_past gauge
agent_bench_kpi_past{kpi="ci_red_per_pr"} 1
agent_bench_kpi_past{kpi="runners_bad"} 0
# HELP agent_bench_kpi_subject The row behind a KPI that names one, as project:id; the value is always 1.
# TYPE agent_bench_kpi_subject gauge
# HELP agent_bench_vital The front-page KPIs from BENCH_VITALS, by the question each answers; the value is its row. Read each one from agent_bench_kpi.
# TYPE agent_bench_vital gauge
agent_bench_vital{question="you",kpi="human_answered_per_day"} 0
agent_bench_vital{question="you",kpi="buzzes_per_day"} 1
agent_bench_vital{question="outcome",kpi="requested_unstarted_h"} 2
agent_bench_vital{question="outcome",kpi="landed_unverified"} 3
agent_bench_vital{question="quality",kpi="rework_candidate_7d"} 4
agent_bench_vital{question="quality",kpi="first_pass_share"} 5
agent_bench_vital{question="cost",kpi="cost_per_merged_item"} 6
# HELP agent_chain_wip Items at each step (a stage-registry state) of the work chain now, from the state files, and at each stage that counts one: dispatch what could start.
# TYPE agent_chain_wip gauge
agent_chain_wip{step="queued"} 0
agent_chain_wip{step="running"} 0
agent_chain_wip{step="review"} 0
agent_chain_wip{step="waiting"} 0
# HELP agent_chain_age_ratio Each step's age p90 over its bound in kpi-thresholds; past 1 is a bottleneck.
# TYPE agent_chain_age_ratio gauge
# HELP agent_chain_score Each step's or stage's measure over its bound (fleet-bench pipeline): a step's age p90 or the minutes dispatch has been held; 1 or more is over.
# TYPE agent_chain_score gauge
# HELP agent_chain_moves Items each step took in and let out over the last hour, from the record.
# TYPE agent_chain_moves gauge
# HELP agent_chain_drift Queue items the record and the queue folders place at different steps.
# TYPE agent_chain_drift gauge
# HELP agent_chain_inbox_drift Lines the record holds in the inbox step against the lines the outbox and every ## Inbox hold, apart.
# TYPE agent_chain_inbox_drift gauge
PROM
)"
}

@test "sample publishes each project's state and open window from hub's cards as fleet_projects.prom" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/cards.json" > "$SANDBOX/bin/cards-stub"
  chmod +x "$SANDBOX/bin/cards-stub"
  export BENCH_HUB_PROJECTS_CMD=cards-stub   # on PATH: the sandbox path has a space
  # game has an open window due in 3 days; web has none; quiet's queue was unread, so no state
  jq -cn '{cards: [
    {name: "game", state: "at risk", window: {version: "v0.2.1", committed: 5, delivered: 2, open: 2, dropped: 1, interrupted: 3, days_left: 3}},
    {name: "web", state: "no window", window: null},
    {name: "quiet", state: "", window: {version: "v1.0.0", committed: 1, delivered: 0, open: 1, dropped: 0, interrupted: 0, days_left: null}}]}' \
    > "$SANDBOX/cards.json"
  brow a lab/game-agent-1:1 WORKING > "$SNAP"
  run sample_at 0
  assert_success
  run cat "$PROM_TEXTFILE_DIR/fleet_projects.prom"
  assert_output "$(cat <<'PROM'
# HELP agent_project_state Each project's state from hub_core::projects::state (stages.md, Project state); the value is always 1.
# TYPE agent_project_state gauge
agent_project_state{project="game",state="at risk"} 1
agent_project_state{project="web",state="no window"} 1
# HELP agent_project_window_rows Rows of each project's open release window by kind: committed at open, delivered, carried (committed and still open), dropped, interrupted.
# TYPE agent_project_window_rows gauge
agent_project_window_rows{project="game",version="v0.2.1",kind="committed"} 5
agent_project_window_rows{project="game",version="v0.2.1",kind="delivered"} 2
agent_project_window_rows{project="game",version="v0.2.1",kind="carried"} 2
agent_project_window_rows{project="game",version="v0.2.1",kind="dropped"} 1
agent_project_window_rows{project="game",version="v0.2.1",kind="interrupted"} 3
agent_project_window_rows{project="quiet",version="v1.0.0",kind="committed"} 1
agent_project_window_rows{project="quiet",version="v1.0.0",kind="delivered"} 0
agent_project_window_rows{project="quiet",version="v1.0.0",kind="carried"} 1
agent_project_window_rows{project="quiet",version="v1.0.0",kind="dropped"} 0
agent_project_window_rows{project="quiet",version="v1.0.0",kind="interrupted"} 0
# HELP agent_project_window_days_left Days until the open window's due day; negative once it has passed, no series when it has no due day.
# TYPE agent_project_window_days_left gauge
agent_project_window_days_left{project="game",version="v0.2.1"} 3
PROM
)"
  # the control: hub unreadable removes the file, so the series go stale instead of flatlining
  export BENCH_HUB_PROJECTS_CMD=false
  run sample_at 600
  assert_success
  assert_output --partial "fleet_projects.prom removed"
  [ ! -e "$PROM_TEXTFILE_DIR/fleet_projects.prom" ]
  [ -s "$PROM_TEXTFILE_DIR/fleet_bench.prom" ]
}

@test "sample with no collector directory writes no metrics and still succeeds" {
  brow a lab/game-agent-1:1 WORKING > "$SNAP"
  run sample_at 0
  assert_success
  [ ! -e "$PROM_TEXTFILE_DIR" ]
}

@test "sample writes the fleet estimate, skips it inside its interval, and a failed run keeps the last one" {
  brow a lab/game-agent-1:1 WORKING > "$SNAP"
  BENCH_FLEET_COST_CMD="echo {\"total\":{\"usd\":1}}" run sample_at 0
  assert_success
  run jq -c .total.usd "$BENCH_FLEET_COST_FILE"
  assert_output 1
  BENCH_FLEET_COST_CMD="echo {\"total\":{\"usd\":2}}" sample_at 600
  run jq -c .total.usd "$BENCH_FLEET_COST_FILE"
  assert_output 1
  touch -d '1 hour ago' "$BENCH_FLEET_COST_FILE"
  run sample_at 1200   # BENCH_FLEET_COST_CMD=false from setup
  assert_success
  assert_output --partial 'fleet-cost: the run failed; the last file stays'
  run jq -c .total.usd "$BENCH_FLEET_COST_FILE"
  assert_output 1
  run compgen -G "$BENCH_FLEET_COST_FILE.*tmp"
  assert_failure
  # the failure waits its interval too, so an outage is one attempt per interval, and every sample
  # inside it says the failure, so triage never reads the red as recovered between attempts (ar-9518)
  BENCH_FLEET_COST_CMD="echo {\"total\":{\"usd\":3}}" run sample_at 1500
  assert_output --partial 'fleet-cost: the run failed; the last file stays'
  run jq -c .total.usd "$BENCH_FLEET_COST_FILE"
  assert_output 1
  touch -d '1 hour ago' "$BENCH_FLEET_COST_FILE"
  BENCH_FLEET_COST_CMD="echo {\"total\":{\"usd\":2}}" run sample_at 1800
  refute_output --partial 'fleet-cost: the run failed'
  run jq -c .total.usd "$BENCH_FLEET_COST_FILE"
  assert_output 2
  # the control: once a run succeeded, a sample inside the wait says nothing
  run sample_at 2100
  refute_output --partial 'fleet-cost: the run failed'
  [ ! -e "$BENCH_FLEET_COST_FILE.failed" ]
}

@test "chain: estimated_token_share reads the estimate, and an estimate that stopped reads as unknown" {
  kpi_setup
  t=$(date +%s)
  jq -cn --argjson e "$t" '{as_of_epoch: $e, coverage: {estimated_token_share: 0.7}}' > "$BENCH_FLEET_COST_FILE"
  BENCH_NOW=$t run "$SUBJECT" chain --json
  assert_equal "$(jq -c '.estimated_token_share["7d"]' <<<"$output")" 0.7
  jq -cn --argjson e "$((t - 7300))" '{as_of_epoch: $e, coverage: {estimated_token_share: 0.7}}' > "$BENCH_FLEET_COST_FILE"
  BENCH_NOW=$t run "$SUBJECT" chain --json
  assert_equal "$(jq -c '.estimated_token_share["7d"]' <<<"$output")" null
}

@test "ETA comes from the session's own measured phases once two phase starts were sampled" {
  row a lab/game-agent-1:1 0 4 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 1 4 > "$SNAP"; sample_at 1800    # phase 1 starts
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 4200    # phase 1 took 40 min
  run jq -r 'select(.phases_done == 2) | [.basis, .per_phase_min, .eta_epoch] | @tsv' "$FLEET_BENCH_DIR/estimates.jsonl"
  # 2 phases left x 40 min from the third sample
  assert_output "$(printf 'session-median(1)\t40\t%s' $((T0 + 4200 + 2 * 40 * 60)))"
}

@test "past BENCH_PROGRESS_SEAL_BYTES the live log seals into progress.d by first epoch, and the ETA still reads every segment" {
  export BENCH_PROGRESS_SEAL_BYTES=1
  row a lab/game-agent-1:1 0 4 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 1 4 > "$SNAP"; sample_at 1800
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 4200
  # each sample sealed the one before it, so the live file holds only the newest
  assert_equal "$(cd "$FLEET_BENCH_DIR/progress.d" && echo *)" "$T0.jsonl $((T0 + 1800)).jsonl"
  assert_equal "$(jq -r .epoch "$FLEET_BENCH_DIR/progress.jsonl")" $((T0 + 4200))
  # the same ETA as one unsealed log: the 40 min phase spans two segments and the live file
  run jq -r 'select(.phases_done == 2) | [.basis, .per_phase_min] | @tsv' "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output "$(printf 'session-median(1)\t40')"
  # a taken name gets _<n>, so a sealed segment is never appended to, and no row is lost
  sample_at 4200; sample_at 4200
  assert_equal "$(cd "$FLEET_BENCH_DIR/progress.d" && echo *)" "$T0.jsonl $((T0 + 1800)).jsonl $((T0 + 4200)).jsonl $((T0 + 4200))_1.jsonl"
  assert_equal "$(cat "$FLEET_BENCH_DIR"/progress.d/*.jsonl "$FLEET_BENCH_DIR/progress.jsonl" | wc -l)" 5
  # negative control: under the cap nothing seals
  rm -rf "$FLEET_BENCH_DIR/progress.d" "$FLEET_BENCH_DIR/progress.jsonl"
  export BENCH_PROGRESS_SEAL_BYTES=4194304
  sample_at 0; sample_at 600
  [ ! -e "$FLEET_BENCH_DIR/progress.d" ]
  assert_equal "$(wc -l < "$FLEET_BENCH_DIR/progress.jsonl")" 2
}

@test "a session with nothing measured falls back to its project's median, then the default" {
  row a lab/game-agent-1:1 0 4 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 1 4 > "$SNAP"; sample_at 600
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 1800    # 20 min phase, project game
  { row a lab/game-agent-1:1 2 4; row b lab/game-agent-2:1 0 3; row c hub/other:1 0 2; } > "$SNAP"
  sample_at 2400
  run jq -r 'select(.session_id != "a") | [.session_id, .basis, .per_phase_min] | @tsv' "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output "$(printf 'b\tproject-median(1)\t20\nc\tdefault\t60')"
}

@test "below BENCH_BASIS_MIN_N measured phases neither the session nor its project makes the ETA" {
  export BENCH_BASIS_MIN_N=3
  row a lab/game-agent-1:1 0 6 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 1 6 > "$SNAP"; sample_at 600
  row a lab/game-agent-1:1 2 6 > "$SNAP"; sample_at 1800    # one 20 min phase measured
  { row a lab/game-agent-1:1 2 6; row b lab/game-agent-2:1 0 3; } > "$SNAP"; sample_at 2400
  run jq -r 'select(.phases_done == 2 or .session_id == "b") | [.session_id, .basis] | @tsv' "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output "$(printf 'a\tdefault\nb\tdefault')"
}

@test "at BENCH_BASIS_MIN_N measured phases the session's own median makes the ETA" {
  export BENCH_BASIS_MIN_N=3
  local i=0
  for off in 0 600 1800 3000 4200; do row a lab/game-agent-1:1 $i 6 > "$SNAP"; sample_at $off; i=$((i + 1)); done
  run jq -r 'select(.phases_done == 4) | [.basis, .per_phase_min] | @tsv' "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output "$(printf 'session-median(3)\t20')"
}

@test "an ETA the newest sample has passed shows as late, and the estimate is not redone" {
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 0          # default: ETA T0 + 120 min
  sample_at 3600
  run "$SUBJECT" eta
  assert_output --partial "$(jq -rn --argjson t $((T0 + 7200)) '$t | strflocaltime("%a %H:%M")')"
  sample_at 9000                                                # 30 min past the ETA
  run "$SUBJECT" eta
  assert_output --partial 'late 30m'
  run "$SUBJECT" report
  assert_output --partial 'late 30m'
  run jq -c '{eta_epoch, late_min}' < <("$SUBJECT" eta --json)
  assert_output "{\"eta_epoch\":$((T0 + 7200)),\"late_min\":30}"
  run jq -s length "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output 1
}

@test "one estimate per phase count, however many samples" {
  row a lab/game-agent-1:1 1 4 > "$SNAP"
  sample_at 0; sample_at 600; sample_at 1200
  run jq -s length "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output 1
}

@test "a finished session scores each estimate once: error and ratio against the sampled finish" {
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 0        # default: ETA T0 + 120 min
  row a lab/game-agent-1:1 4 4 true > "$SNAP"; sample_at 10800   # finished at 180 min
  sample_at 11400
  run jq -r '[.error_min, .ratio, .horizon_min, .done_bound] | @tsv' "$FLEET_BENCH_DIR/scores.jsonl"
  assert_output "$(printf '60\t1.5\t120\tsampled')"
}

@test "negative control: an ETA that was right scores zero error, so the error is not a constant" {
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 4 4 true > "$SNAP"; sample_at 7200    # exactly the 120 min predicted
  run jq -r '[.error_min, .ratio] | @tsv' "$FLEET_BENCH_DIR/scores.jsonl"
  assert_output "$(printf '0\t1')"
}

@test "a hand-entered estimate for a session first sampled already finished is an upper bound" {
  mkdir -p "$FLEET_BENCH_DIR"
  jq -cn --argjson t "$T0" '{session_id:"a", target:"hub/x:1", project:"x", basis:"shepherd-guess",
    made_epoch:$t, eta_epoch:($t + 1800), phases_done:1, phases_total:2}' > "$FLEET_BENCH_DIR/estimates.jsonl"
  row a hub/x:1 2 2 true > "$SNAP"; sample_at 3600
  run jq -r '[.basis, .error_min, .done_bound] | @tsv' "$FLEET_BENCH_DIR/scores.jsonl"
  assert_output "$(printf 'shepherd-guess\t30\tupper')"
}

@test "eta --json gives each live session its newest estimate, and none once finished" {
  { row a lab/game-agent-1:1 1 3; row b lab/game-agent-2:1 2 2 true; } > "$SNAP"; sample_at 0
  run "$SUBJECT" eta --json
  assert_success
  run jq -sc 'map({target, eta_epoch})' <<<"$output"
  assert_output "[{\"target\":\"lab/game-agent-1:1\",\"eta_epoch\":$((T0 + 2 * 3600))},{\"target\":\"lab/game-agent-2:1\",\"eta_epoch\":null}]"
}

@test "eta --json starts the open phase at the first sample after phases_done last moved" {
  row a lab/game-agent-1:1 1 3 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 2 3 > "$SNAP"; sample_at 600; sample_at 1200
  row b lab/game-agent-2:1 0 2 > "$SNAP"; sample_at 1800   # first seen now: its phase starts here
  { row a lab/game-agent-1:1 2 3; row b lab/game-agent-2:1 0 2; } > "$SNAP"; sample_at 2400
  run jq -sc 'map({target, phase_since_epoch, phase_min})' < <("$SUBJECT" eta --json)
  assert_output "[{\"target\":\"lab/game-agent-1:1\",\"phase_since_epoch\":$((T0 + 600)),\"phase_min\":60},{\"target\":\"lab/game-agent-2:1\",\"phase_since_epoch\":$((T0 + 1800)),\"phase_min\":60}]"
}

@test "eta --json gives the open phase's work-time base: active_min at its first sample that has one (ar-528)" {
  ROW_ACTIVE=10 row a lab/game-agent-1:1 1 3 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 2 3 > "$SNAP"; sample_at 600     # sampled before samples carried active_min
  ROW_ACTIVE=40 row a lab/game-agent-1:1 2 3 > "$SNAP"; sample_at 1200
  ROW_ACTIVE=55 row a lab/game-agent-1:1 2 3 > "$SNAP"; sample_at 1800
  run jq -c '[.phase_since_epoch, .phase_active_base]' < <("$SUBJECT" eta --json)
  assert_output "[$((T0 + 600)),40]"
  row b lab/game-agent-2:1 0 2 > "$SNAP"; sample_at 2400  # none sampled yet: no base, so no verdict
  run jq -c 'select(.session_id == "b") | .phase_active_base' < <("$SUBJECT" eta --json)
  assert_output null
}

@test "report prints the live table and the accuracy line" {
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 4 4 true > "$SNAP"; sample_at 10800
  run "$SUBJECT" report
  assert_success
  assert_output --partial 'lab/game-agent-1:1'
  assert_output --partial 'default: 1 scored, median error 60 min'
  assert_output --partial 'fleet-bench last outcome: WORKED'
}

# past_scores <basis> <ratio>...: scored ETAs of that basis, as earlier sessions left them
past_scores() {
  local b="$1" r i=0; shift
  mkdir -p "$FLEET_BENCH_DIR"
  for r in "$@"; do
    i=$((i + 1))
    printf '{"session_id":"old%s","basis":"%s","made_epoch":%s,"error_min":0,"ratio":%s}\n' "$i" "$b" "$i" "$r" >> "$FLEET_BENCH_DIR/scores.jsonl"
  done
}

@test "calibration: a basis with enough scores scales new ETAs by its median ratio, and only its own" {
  past_scores 'project-median(9)' 0.2 0.3 0.3 0.4 0.5
  past_scores 'session-median(2)' 3 3 3 3 3      # another basis: must not leak into this one
  row a lab/game-agent-1:1 0 4 > "$SNAP"; sample_at 0
  row a lab/game-agent-1:1 1 4 > "$SNAP"; sample_at 600
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 1800    # 20 min phase, project game
  { row a lab/game-agent-1:1 2 4; row b lab/game-agent-2:1 0 3; } > "$SNAP"; sample_at 2400
  run jq -c 'select(.session_id == "b") | {eta_epoch, factor, factor_n, cal_eta_epoch}' "$FLEET_BENCH_DIR/estimates.jsonl"
  # raw: 3 phases x 20 min = 60 min; calibrated: x0.3 = 18 min
  assert_output "{\"eta_epoch\":$((T0 + 2400 + 3600)),\"factor\":0.3,\"factor_n\":5,\"cal_eta_epoch\":$((T0 + 2400 + 1080))}"
  BENCH_NOW=$((T0 + 2400)) run "$SUBJECT" eta --json
  run jq -c 'select(.session_id == "b") | {eta_epoch, raw_eta_epoch, factor, basis}' <<<"$output"
  assert_output "{\"eta_epoch\":$((T0 + 3480)),\"raw_eta_epoch\":$((T0 + 6000)),\"factor\":0.3,\"basis\":\"project-median(1) x0.3 (n=5)\"}"
  run "$SUBJECT" eta
  assert_output --partial "$(date -d "@$((T0 + 3480))" '+%a %H:%M')"
  assert_output --partial 'project-median(1) x0.3 (n=5)'
}

@test "negative control: below BENCH_CAL_MIN_N scores the raw ETA is shown, unscaled" {
  past_scores default 0.3 0.3 0.3 0.3
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 0
  run jq -c '{eta_epoch, factor, cal_eta_epoch}' "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output "{\"eta_epoch\":$((T0 + 7200)),\"factor\":null,\"cal_eta_epoch\":null}"
  run "$SUBJECT" eta --json
  run jq -c '{eta_epoch, basis}' <<<"$output"
  assert_output "{\"eta_epoch\":$((T0 + 7200)),\"basis\":\"default\"}"
  # one more score crosses the minimum, so the same history now calibrates
  rm "$FLEET_BENCH_DIR/estimates.jsonl"; past_scores default 0.3
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 600
  run jq -r .factor "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output 0.3
}

@test "calibration factor is clamped to BENCH_CAL_MIN and BENCH_CAL_MAX" {
  past_scores default 0.05 0.05 0.05 0.05 0.05
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 0
  run jq -r .factor "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output 0.25
  rm "$FLEET_BENCH_DIR"/*.jsonl
  past_scores default 9 9 9 9 9
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 0
  run jq -r .factor "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output 4
}

@test "accuracy --json: one object per basis kind, with the factor calibration uses and none below the minimum" {
  past_scores 'project-median(9)' 0.2 0.3 0.3 0.4 0.5
  past_scores 'project-median(12)' 0.1 0.3
  past_scores 'session-median(2)' 3 3
  run "$SUBJECT" accuracy --json
  assert_success
  run jq -sc 'map({basis, n, n_ratio, median_ratio, median_abs_error_min, factor})' <<<"$output"
  assert_output '[{"basis":"project-median","n":7,"n_ratio":7,"median_ratio":0.3,"median_abs_error_min":0,"factor":0.3},{"basis":"session-median","n":2,"n_ratio":2,"median_ratio":3,"median_abs_error_min":0,"factor":null}]'
  run "$SUBJECT" accuracy
  assert_failure 2
}

@test "no feedback loop: a calibrated ETA is scored raw and calibrated, and the factor comes from the raw ratio" {
  past_scores default 0.5 0.5 0.5 0.5 0.5
  row a lab/game-agent-1:1 2 4 > "$SNAP"; sample_at 0           # raw 120 min, calibrated 60 min
  row a lab/game-agent-1:1 4 4 true > "$SNAP"; sample_at 3600   # finished at exactly 60 min
  run jq -c 'select(.session_id == "a") | {ratio, error_min, cal_ratio, cal_error_min}' "$FLEET_BENCH_DIR/scores.jsonl"
  # raw ratio stays 0.5: had it been scored against the calibrated ETA it would read 1 and undo the factor
  assert_output '{"ratio":0.5,"error_min":-60,"cal_ratio":1,"cal_error_min":0}'
  row b lab/game-agent-2:1 2 4 > "$SNAP"; sample_at 4200
  run jq -r 'select(.session_id == "b") | [.factor, .factor_n] | @tsv' "$FLEET_BENCH_DIR/estimates.jsonl"
  assert_output "$(printf '0.5\t6')"
  run "$SUBJECT" report
  assert_output --partial 'default calibrated: 1 scored, median error 0 min'
  BENCH_NOW=$((T0 + 4200)) run "$SUBJECT" headline
  assert_output --partial '1 ETAs scored, median 0.5x of predicted (1 calibrated, median 1x)'
}

@test "a new plan is a new timeline: the gap across the switch is not measured as a phase" {
  rowj 'plan_file: "p1", phases_done: 1' > "$SNAP"; sample_at 0
  rowj 'plan_file: "p1", phases_done: 2' > "$SNAP"; sample_at 600       # first p1 phase start seen; its length is unknown
  rowj 'plan_file: "p1", phases_done: 3' > "$SNAP"; sample_at 1200      # p1 phase 2 took 10 min
  rowj 'plan_file: "p2", phases_done: 0, phases_total: 3' > "$SNAP"; sample_at 1800
  rowj 'plan_file: "p2", phases_done: 1, phases_total: 3' > "$SNAP"; sample_at 9000   # 2h after the switch
  run jq -r 'select(.phases_total == 3 and .phases_done == 1) | [.basis, .per_phase_min] | @tsv' "$FLEET_BENCH_DIR/estimates.jsonl"
  # only p1's measured 10-min phase counts; the p1 -> p2 jump is not a 2h phase
  assert_output "$(printf 'session-median(1)\t10')"
}

@test "scorecard minutes: each sample owns the gap to the next, capped at two cadences" {
  rowj 'bucket: "WORKING"' > "$SNAP"; sample_at 0
  rowj 'bucket: "NEEDS"' > "$SNAP"; sample_at 600        # 10 min working
  rowj 'bucket: "STALLED"' > "$SNAP"; sample_at 1200     # 10 min waiting on you
  rowj 'bucket: "WORKING"' > "$SNAP"; sample_at 12000    # 3h gap: a sampler outage, counts 20 min
  run bash -c 'source "$1"; BENCH_NOW=$2 window_stats $2 | jq -r "[.working_min, .waiting_min, .stalled_min] | @tsv"' _ "$SUBJECT_SRC" $((T0 + 12000))
  assert_output "$(printf '10\t10\t20')"
}

@test "a STALLED session the human holds open (manual or stay) is held, not stalled (ar-5151)" {
  rowj 'bucket: "STALLED", labels: ["manual"]' > "$SNAP"; sample_at 0
  rowj 'bucket: "STALLED", labels: ["stay"]' > "$SNAP"; sample_at 600
  rowj 'bucket: "WORKING", labels: ["manual"]' > "$SNAP"; sample_at 1200   # held open while working is still working
  rowj 'bucket: "STALLED", labels: ["shepherd"]' > "$SNAP"; sample_at 1800   # negative control: no hold, a stall
  rowj 'bucket: "WORKING"' > "$SNAP"; sample_at 2400
  run jq -c '.held' "$FLEET_BENCH_DIR/progress.jsonl"
  assert_output "$(printf 'true\ntrue\ntrue\nfalse\nfalse')"
  run bash -c 'source "$1"; BENCH_NOW=$2 window_stats $2 | jq -r "[.working_min, .stalled_min, .minutes.HELD] | @tsv"' _ "$SUBJECT_SRC" $((T0 + 2400))
  assert_output "$(printf '10\t10\t20')"
}

@test "sample publishes the hosts each after-merge apply item owns as fleet_after_merge.prom, and removes it when the queue is unreadable" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  printf '#!/usr/bin/env bash\necho "$*" >> "%s.args"\ncat "%s"\n' "$SANDBOX/items.json" "$SANDBOX/items.json" > "$SANDBOX/bin/items-stub"
  chmod +x "$SANDBOX/bin/items-stub"
  export BENCH_ALL_ITEMS_CMD=items-stub   # on PATH: the sandbox path has a space
  q=$(date -ud "@$T0" +%FT%TZ)
  # a: open, one role on two hosts; b: an "all" item (no Command:) closed ok; c: closed failed;
  # d: closed ok before the window; e: no Roles: line (the helm step), never counted
  jq -cn --arg q "$q" --arg old "$(date -ud "@$((T0 - 3 * 86400))" +%FT%TZ)" '
    {slug: "a", project: "home-config", state: "queued", queued: $q, task: "x\nRoles: ci-host\nCommand: ansible-playbook playbooks/site.yml --limit ms-a2,razer-laptop --tags ci"},
    {slug: "b", project: "home-config", state: "done", status: "ok", queued: $q, finished: $q, task: "x\nRoles: all"},
    {slug: "c", project: "home-config", state: "done", status: "failed", queued: $q, finished: $q, task: "x\nRoles: all"},
    {slug: "d", project: "home-config", state: "done", status: "ok", queued: $old, finished: $old, task: "x\nRoles: all"},
    {slug: "e", project: "home-config", state: "queued", queued: $q, task: "run the helm upgrade"}' > "$SANDBOX/items.json"
  brow a lab/game-agent-1:1 WORKING > "$SNAP"
  run sample_at 0
  assert_success
  grep -qxF -- "--since $(date -ud "@$((T0 - 2 * 86400))" +%F)" "$SANDBOX/items.json.args"   # epics_step reads it too, with no --since
  run grep -v '^#' "$PROM_TEXTFILE_DIR/fleet_after_merge.prom"
  assert_output "$(cat <<PROM
agent_after_merge_open_since_seconds{project="home-config",item="a",inventory_host="ms-a2"} $T0
agent_after_merge_open_since_seconds{project="home-config",item="a",inventory_host="razer-laptop"} $T0
agent_after_merge_applied_seconds{project="home-config",item="b",inventory_host="all"} $T0
PROM
)"
  # the control: an unreadable queue removes the file, so ConvergenceDrift fires instead of trusting an old list
  export BENCH_ALL_ITEMS_CMD=false
  run sample_at 600
  assert_success
  assert_output --partial "fleet_after_merge.prom removed"
  [ ! -e "$PROM_TEXTFILE_DIR/fleet_after_merge.prom" ]
}
