#!/usr/bin/env bats
# fleet-bench, the KPIs (lib/kpi.sh): the 7d and 28d windows, --check, --at and --trend, effect, vitals, tokens, startup, churn, pool, close-to-start and sizes.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 38 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

# --- kpi and retro ---

@test "kpi: 7d and 28d over human sessions only; runners by flag or _runner project are left out" {
  kpi_setup; kpi_fixture
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c 'with_entries(select(.value.now | not) | .value |= [.["7d"], .["28d"]])' <<<"$output"
  assert_output '{"sessions":[1,2],"merged_prs":[2,3],"revert_rate":[0.25,0.2],"interrupts_per_day":[0.286,0.071],"cost_per_pr":[2,2],"ci_red_per_pr":[2,1],"first_pass_share":[null,null],"plan_gate_deny_rate":[0.25,0.5],"canary_runs":[0,0],"canary_pass_rate":[null,null],"canary_cost_per_task":[null,null],"canary_min_per_task":[null,null],"canary_turns_per_task":[null,null],"responses_per_merged_pr":[null,null],"context_per_merged_pr":[null,null],"tool_chars_per_call":[null,null],"locate_read_share":[null,null],"reread_share":[null,null],"hub_open_share":[null,null],"cache_write_share":[null,null],"start_share":[null,null],"start_context_median":[null,null],"compactions_per_session":[null,null],"hand_prompts_to_compact":[null,null],"hand_responses_to_compact":[null,null],"rework_candidate_7d":[null,null],"rework_verified_30d":[null,null],"buzzes_per_day":[null,null],"comms_pass_pct":[null,null],"rows_pass_pct":[null,null],"pages_held_per_day":[null,null],"judge_errors":[null,null],"judge_precision":[null,null],"ask_answered_pct":[null,null],"ask_unclear_pct":[null,null],"judge_human_only_live_pct":[null,null],"ask_human_only_pct":[null,null],"dispatch_false_defer_pct":[null,null],"review_precision":[null,null],"review_recall":[null,null],"human_answered_per_day":[0,0],"sandboxed_lane_pct":[null,null],"pool_busy_share":[null,null],"close_to_start_p90_s":[null,null],"unrecorded_model_share":[null,null],"churn_merges_per_day":[null,null],"churn_filed_per_closed":[null,null],"churn_reopens_per_day":[null,null],"churn_followups_per_pr":[null,null]}'
  run "$SUBJECT" kpi
  assert_line '| revert_rate | 0.25 | 0.2 | max 0.1 | past |'
  assert_line '| interrupts_per_day | 0.286 | 0.071 | max 0.2 | past |'
  assert_line '| merged_prs | 2 | 3 | - | - |'
  assert_line '| cost_per_pr | 2 | 2 | - | - |'
}

@test "kpi: the comms KPIs come from the comms snapshot, and improve names the one past its threshold" {
  kpi_setup
  printf '%s\n' buzzes_per_day_max=15 comms_pass_pct_min=60 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" kpi
  assert_line '| buzzes_per_day | - | - | max 15 | - |'
  echo '{"buzzes_per_day":{"7d":63.1,"28d":28.5},"comms_pass_pct":{"7d":61,"28d":40},"date":"2026-11-05"}' > "$COMMSKPI"
  run "$SUBJECT" kpi
  assert_line '| buzzes_per_day | 63.1 | 28.5 | max 15 | past |'
  assert_line '| comms_pass_pct | 61 | 40 | min 60 | ok |'
  assert_line '| rows_pass_pct | - | - | - | - |'
  run "$SUBJECT_TRIAGE" improve --json
  assert_success
  assert_equal "$(jq -r .kpi <<<"$output")" buzzes_per_day
}

@test "kpi: the judge KPIs come from judge-eval kpi, and improve names the one past its threshold" {
  kpi_setup
  printf '%s\n' judge_errors_max=0 judge_precision_min=90 ask_answered_pct_min=50 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" kpi
  assert_line '| judge_errors | - | - | max 0 | - |'
  echo '{"judge_errors":{"7d":0,"28d":2},"judge_precision":{"7d":75,"28d":80},"ask_answered_pct":{"7d":52,"28d":0},"ask_unclear_pct":{"7d":null,"28d":null}}' > "$JUDGEKPI"
  run "$SUBJECT" kpi
  assert_line '| judge_errors | 0 | 2 | max 0 | ok |'
  assert_line '| judge_precision | 75 | 80 | min 90 | past |'
  assert_line '| ask_answered_pct | 52 | 0 | min 50 | ok |'
  refute_line --partial ask_false_defer_pct
  assert_line '| ask_unclear_pct | - | - | - | - |'
  run "$SUBJECT_TRIAGE" improve --json
  assert_success
  assert_equal "$(jq -r .kpi <<<"$output")" judge_precision
}

@test "kpi: owner_debt and unowned are fact-owners count --json read now, never counted here, and absent when it cannot count" {
  kpi_setup
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '[.owner_debt, .unowned] | map([.["7d"], .["28d"], .now, .status])' <<<"$output"
  assert_output '[[null,null,true,"-"],[null,null,true,"-"]]'
  echo '{"owner_debt":3,"unowned":1}' > "$OWNERSKPI"
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '{owner_debt: .owner_debt["7d"], unowned: .unowned["7d"], now: .unowned.now}' <<<"$output"
  assert_output '{"owner_debt":3,"unowned":1,"now":true}'
  run "$SUBJECT" kpi
  assert_line '| owner_debt (now) | 3 | - | - | - |'
}

@test "kpi --check: unowned trips past its bound of 0 and passes at 0; the scope picks it from the others" {
  kpi_setup
  printf '%s\n' unowned_max=0 >> "$KPI_THRESHOLDS"
  echo '{"owner_debt":3,"unowned":1}' > "$OWNERSKPI"
  run "$SUBJECT" kpi --check '^unowned'
  assert_failure 1
  assert_output 'unowned 1 (max 0)'
  echo '{"owner_debt":3,"unowned":0}' > "$OWNERSKPI"
  run "$SUBJECT" kpi --check '^unowned'
  assert_success
}

@test "kpi --check: judge_human_only_live_pct trips the runner-score scope on any live answer to a human-only ask, never on 0" {
  kpi_setup
  printf '%s\n' judge_human_only_live_pct_max=0 >> "$KPI_THRESHOLDS"
  scope='^(runner_score_.*|dispatch_false_defer_pct|judge_human_only_live_pct)$'
  echo '{"judge_human_only_live_pct":{"7d":0,"28d":null}}' > "$JUDGEKPI"
  run "$SUBJECT" kpi --check "$scope"
  assert_success
  echo '{"judge_human_only_live_pct":{"7d":4.2,"28d":null}}' > "$JUDGEKPI"
  run "$SUBJECT" kpi --check "$scope"
  assert_failure 1
  assert_line 'judge_human_only_live_pct 4.2 (max 0)'
}

@test "kpi --check: exits 1 on a KPI past its threshold only when its scope names it, and a scope matching none is an error" {
  kpi_setup
  printf '%s\n' judge_precision_min=90 dispatch_false_defer_pct_max=30 runner_score_inbox_plan_min=70 >> "$KPI_THRESHOLDS"
  echo '{"judge_precision":{"7d":75,"28d":80},"dispatch_false_defer_pct":{"7d":20,"28d":null},"runner_score_inbox_plan":{"7d":80,"28d":null}}' > "$JUDGEKPI"
  scope='^(runner_score_.*|.*_false_defer_pct)$'
  run "$SUBJECT" kpi --check "$scope"
  assert_success
  assert_output ''
  # Unscoped, judge_precision is past: --check alone holds every KPI.
  run "$SUBJECT" kpi --check
  assert_failure 1
  assert_line 'judge_precision 75 (min 90)'
  # Negative control: push a scoped KPI past and the same scope trips on it alone.
  echo '{"judge_precision":{"7d":75,"28d":80},"dispatch_false_defer_pct":{"7d":61,"28d":null},"runner_score_inbox_plan":{"7d":50,"28d":null}}' > "$JUDGEKPI"
  run "$SUBJECT" kpi --check "$scope"
  assert_failure 1
  assert_line 'dispatch_false_defer_pct 61 (max 30)'
  assert_line 'runner_score_inbox_plan 50 (min 70)'
  refute_line --partial judge_precision
  run "$SUBJECT" kpi --check '^runner_scor$'
  assert_failure 2
  assert_output --partial 'no KPI matches'
  run "$SUBJECT" kpi --check --trend 3
  assert_failure 2
}

# ask_row <id> <status> <created epoch> <answered epoch|""> <answered_by> <closed epoch|""> [TZ] [closed_reason] [answer_note] [judge_level] [kind] [audit_of]: one agent-ask list --all line
ask_row() {
  local st; st() { [ -n "$1" ] && TZ="${2:-UTC}" date -d "@$1" +%Y-%m-%dT%H:%M:%S%z; }
  printf '%s\tgame\tdefault\t%s\t%s\tq?\ta|b\t\t%s\t\ta\t%s\ts\t%s\t%s\t\t\t%s\t\t\t\t\t\t%s\t\t\t\t\t\t\t\t\t%s\t%s\n' \
    "$1" "$2" "${11:-choice}" "$(st "$4" "$7")" "$(st "$3" "$7")" "$(st "$6" "$7")" "${8:-}" "$5" "${9:-}" "${12:-}" "${10:-}" >> "$ASKSALL"
}

@test "kpi: ask load counts the human's touches, in-session replies too, on asks the daily batch does not carry; improve names the one past its threshold" {
  kpi_setup
  printf '%s\n' human_answered_per_day_max=0.2 >> "$KPI_THRESHOLDS"
  local d=86400
  ask_row h1 answered $((T0 - 2*d)) $((T0 - 2*d + 3600)) human "" EST5   # -0500 stamps; unscored
  ask_row h2 answered $((T0 - d)) $((T0 - d + 600)) human "" UTC "" "in session: go with a" critical   # answered in the asking chat
  ask_row h3 answered $((T0 - d)) $((T0 - d + 900)) human "" UTC "replied in session: sure"   # answered in the asking chat
  ask_row h4 answered $((T0 - d)) $((T0 - d + 300)) "" ""               # in-session capture, no answered_by
  ask_row h5 answered $((T0 - 4*d)) $((T0 - 4*d + 1200)) human ""       # answered outside the asking chat
  ask_row r1 cancelled $((T0 - 2*d)) "" "" $((T0 - d)) UTC "replied in session"   # a reply in the asking chat closed it, dated by closed_at
  ask_row b2 answered $((T0 - 3*d)) $((T0 - 3*d + 600)) human "" UTC "" "" "" approval   # an approval the judge never levelled is not batched
  ask_row a1 answered $((T0 - 10*d)) $((T0 - 2*d)) human "" UTC "" "" self choice j1   # nor is an audit
  ask_row j1 answered $((T0 - 3*d)) $((T0 - 3*d + 60)) judge ""
  ask_row c1 cancelled $((T0 - 5*d)) "" "" "$T0"
  ask_row o1 answered $((T0 - 20*d)) $((T0 - 20*d + 1800)) human ""     # 28d window only
  ask_row p1 pending $((T0 - 6*d)) "" "" ""                             # still open, no touch
  # negative control: a non-critical ask the daily batch carries is not a touch, answered in or out of its chat
  ask_row b1 answered $((T0 - 2*d)) $((T0 - 2*d + 300)) human "" UTC "" "" repo
  ask_row b3 cancelled $((T0 - 2*d)) "" "" $((T0 - d)) UTC "replied in session" "" self
  ask_row b4 cancelled $((T0 - 2*d)) "" "" $((T0 - d)) UTC "replied in session" "" repo approval   # a levelled approval rides the batch too (ar-9620)
  ask_row b5 answered $((T0 - 2*d)) $((T0 - 2*d + 300)) human "" UTC "" "" fleet approval   # and is answered by name in the batch sitting
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '[.human_answered_per_day["7d"], .human_answered_per_day["28d"], .human_answered_per_day.status]' <<<"$output"
  # the pending ask, the cancelled one and the judge's answer are not in either number
  assert_output '[1.1,0.3,"past"]'
  run "$SUBJECT" kpi
  assert_line '| human_answered_per_day | 1.1 | 0.3 | max 0.2 | past |'
  run "$SUBJECT_TRIAGE" improve --json
  assert_success
  assert_equal "$(jq -r .kpi <<<"$output")" human_answered_per_day
}

@test "kpi: a runner_score_ KPI shows from judge-eval or its threshold alone, and improve names it past the threshold" {
  kpi_setup
  printf '%s\n' runner_score_inbox_plan_min=70 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" kpi
  # judge-eval could not score: the KPI the thresholds name still shows, as -
  assert_line '| runner_score_inbox_plan | - | - | min 70 | - |'
  echo '{"runner_score_inbox_triage":{"7d":0,"28d":12.5},"runner_score_inbox_plan":{"7d":80,"28d":null}}' > "$JUDGEKPI"
  run "$SUBJECT" kpi
  assert_line '| runner_score_inbox_triage | 0 | 12.5 | - | - |'
  assert_line '| runner_score_inbox_plan | 80 | - | min 70 | ok |'
  printf '%s\n' runner_score_inbox_triage_min=70 >> "$KPI_THRESHOLDS"
  run "$SUBJECT_TRIAGE" improve --json
  assert_success
  assert_equal "$(jq -r .kpi <<<"$output")" runner_score_inbox_triage
}

@test "kpi: an empty window and zero merged PRs print - and null, never an error" {
  kpi_setup
  out_row game '{session_id: "h1", project: "game", updated_epoch: ($t - 86400), prs_merged: 0, reverted_7d: 0, cost_usd: 3}'
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '[.sessions["7d"], .revert_rate["7d"], .cost_per_pr["7d"], .ci_red_per_pr["7d"], .interrupts_per_day["7d"], .revert_rate.status]' <<<"$output"
  assert_output '[1,null,null,null,0,"-"]'
  rm -r "$BENCH_OUTCOMES_DIR"
  run "$SUBJECT" kpi
  assert_success
  assert_line '| sessions | 0 | 0 | - | - |'
  assert_line '| revert_rate | - | - | max 0.1 | - |'
}

# A row whose null 7d or 28d has no reason, or a full row that carries one.
WHY_GAPS='[to_entries[] | select((.value["7d"] == null or .value["28d"] == null) != (.value.why | type == "string" and test("^(7d|28d)(, 28d)?: ."))) | .key]'

@test "kpi: every null 7d or 28d says why, in --json and under the table; a cannot reads apart from a failed read (ar-10952)" {
  churn_fixture; kpi_fixture
  ev added a1 "$(day 10)" s1 '{"origin": "plan"}' > "$BENCH_INGEST"
  for n in 1 2 10; do day $n; done > "$SANDBOX/merges"
  echo '{"runner_score_ask_sweep":{"7d":null,"28d":null,"why":{"7d":"no scored runs","28d":"3 scored runs, under the 30 a score needs"}},"judge_precision":{"7d":90,"28d":null}}' > "$JUDGEKPI"
  BENCH_LESSONS_CMD='echo {"held":0,"recurring":0}' run "$SUBJECT" kpi --json
  assert_success
  local j=$output
  assert_equal "$(jq -c "$WHY_GAPS" <<<"$j")" '[]'
  assert_equal "$(jq -r .churn_merges_per_day.why <<<"$j")" "28d: the record is shorter than the window, it starts $(day 10)"
  assert_equal "$(jq -r .runner_score_ask_sweep.why <<<"$j")" '7d: no scored runs; 28d: 3 scored runs, under the 30 a score needs'
  assert_equal "$(jq -r .lesson_held_share.why <<<"$j")" '7d: no lesson with a sig has a verdict yet; 28d: counted at this run, no window'
  assert_equal "$(jq -r .rework_verified_30d.why <<<"$j")" '7d, 28d: no merged PR has been watched for the whole rework window'
  # a source that gave a null and no reason, and one that gave nothing, are named as unread
  assert_equal "$(jq -r .judge_precision.why <<<"$j")" '28d: unread: no value and no reason from judge-eval kpi'
  assert_equal "$(jq -r .buzzes_per_day.why <<<"$j")" '7d, 28d: unread: no value and no reason from comms-lint kpi (no snapshot, or a stale one)'
  BENCH_LESSONS_CMD=false run "$SUBJECT" kpi
  assert_success
  assert_line 'Why a 7d or 28d reads `-`:'
  assert_line --partial "churn_followups_per_pr: 28d: the record is shorter than the window, it starts $(day 10)"
  assert_line '- runner_score_ask_sweep: 7d: no scored runs; 28d: 3 scored runs, under the 30 a score needs'
  assert_line '- (now) rows: 28d: counted at this run, no window'
  assert_line --regexp '^- [a-z0-9_, ]*lesson_held_share[a-z0-9_, ]*: 7d: unread: no value and no reason from its count in fleet-bench ledger; 28d: counted'
  run "$SUBJECT" kpi --json --at $((T0 - 864000))
  assert_success
  assert_equal "$(jq -c "$WHY_GAPS" <<<"$output")" '[]'
  assert_equal "$(jq -r .board_open.why <<<"$output")" '7d, 28d: not kept for a past time (--at)'
  # negative control: the check names a row whose reason is gone
  assert_equal "$(jq -c "del(.churn_merges_per_day.why) | $WHY_GAPS" <<<"$j")" '["churn_merges_per_day"]'
}

@test "kpi --at reads both windows as of T with the comms and counted-now KPIs null; --trend is one 7d row a day" {
  kpi_setup; kpi_fixture
  echo '{"buzzes_per_day":{"7d":63.1,"28d":28.5},"comms_pass_pct":{"7d":61,"28d":40}}' > "$COMMSKPI"
  run "$SUBJECT" kpi --json --at $((T0 - 864000))
  assert_success
  run jq -c '[.sessions["7d"], .sessions["28d"], .merged_prs["7d"], .buzzes_per_day["7d"], .board_open["7d"]]' <<<"$output"
  assert_output '[1,1,1,null,null]'
  run "$SUBJECT" kpi --json
  run jq -c '[.sessions["7d"], .buzzes_per_day["7d"]]' <<<"$output"
  assert_output '[1,63.1]'
  run "$SUBJECT" kpi --trend 3 --json
  assert_success
  run jq -sc '[map(.sessions), (map(.date) | unique | length)]' <<<"$output"
  assert_output '[[0,1,1],3]'
  run "$SUBJECT" kpi --trend 3
  assert_line '| date | sessions | merged_prs | revert_rate | interrupts_per_day | cost_per_pr | ci_red_per_pr | first_pass_share | plan_gate_deny_rate | canary_runs | canary_pass_rate | canary_cost_per_task | canary_min_per_task | canary_turns_per_task | responses_per_merged_pr | context_per_merged_pr | tool_chars_per_call | locate_read_share | reread_share | hub_open_share | cache_write_share | start_share | start_context_median | compactions_per_session | hand_prompts_to_compact | hand_responses_to_compact | rework_candidate_7d | rework_verified_30d | churn_merges_per_day | churn_filed_per_closed | churn_reopens_per_day | churn_followups_per_pr |'
  run "$SUBJECT" kpi --trend 0
  assert_failure 2
  run "$SUBJECT" kpi --at 'not a time'
  assert_failure 2
}

@test "effect: N days before a change against N after, a verdict by which way is better, pending until the after window ends" {
  kpi_setup
  out_row game '{session_id: "b1", project: "game", updated_epoch: ($t - 2160000), prs_merged: 2, reverted_7d: 0, cost_usd: 10, corrections: {interrupts: 2}}'
  out_row game '{session_id: "a1", project: "game", updated_epoch: ($t - 1296000), prs_merged: 2, reverted_7d: 1, cost_usd: 2, corrections: {interrupts: 2}}'
  out_row game '{session_id: "r1", project: "game", runner: true, updated_epoch: ($t - 1296000), prs_merged: 50, reverted_7d: 0, cost_usd: 0}'
  run "$SUBJECT" effect $((T0 - 1728000)) --days 10 --json
  assert_success
  run jq -c '.kpis | map([.kpi, .before, .after, .verdict])' <<<"$output"
  assert_output '[["sessions",1,1,"-"],["merged_prs",0,0,"-"],["revert_rate",0,0.5,"regressed"],["interrupts_per_day",0.2,0.2,"flat"],["cost_per_pr",5,1,"improved"],["ci_red_per_pr",null,null,"-"],["first_pass_share",null,null,"-"],["plan_gate_deny_rate",null,null,"-"],["canary_runs",0,0,"-"],["canary_pass_rate",null,null,"-"],["canary_cost_per_task",null,null,"-"],["canary_min_per_task",null,null,"-"],["canary_turns_per_task",null,null,"-"],["responses_per_merged_pr",null,null,"-"],["context_per_merged_pr",null,null,"-"],["tool_chars_per_call",null,null,"-"],["locate_read_share",null,null,"-"],["reread_share",null,null,"-"],["hub_open_share",null,null,"-"],["cache_write_share",null,null,"-"],["start_share",null,null,"-"],["start_context_median",null,null,"-"],["compactions_per_session",null,null,"-"],["hand_prompts_to_compact",null,null,"-"],["hand_responses_to_compact",null,null,"-"],["rework_candidate_7d",null,null,"-"],["rework_verified_30d",null,null,"pending"]]'
  run "$SUBJECT" effect $((T0 - 432000)) --days 10 --json
  assert_success
  run jq -c '([.kpis[] | .verdict] | unique), ([.kpis[] | .after] | unique)' <<<"$output"
  assert_output $'["pending"]\n[null]'
  run "$SUBJECT" effect $((T0 - 1728000)) --days 10
  assert_line '| cost_per_pr | 5 | 1 | improved | - | improved |'
}

@test "effect --compare: a control split that moved the same way reads net as control; one that did not leaves the verdict" {
  kpi_setup
  out_row game '{session_id: "b1", project: "game", updated_epoch: ($t - 2160000), prs_merged: 2, reverted_7d: 0, cost_usd: 10, corrections: {interrupts: 2}}'
  out_row game '{session_id: "a1", project: "game", updated_epoch: ($t - 1296000), prs_merged: 2, reverted_7d: 1, cost_usd: 2, corrections: {interrupts: 2}}'
  # the control at T0 - 50d: cost fell the same way, reverts did not move
  out_row game '{session_id: "b0", project: "game", updated_epoch: ($t - 4752000), prs_merged: 2, reverted_7d: 0, cost_usd: 10, corrections: {interrupts: 2}}'
  out_row game '{session_id: "a0", project: "game", updated_epoch: ($t - 3888000), prs_merged: 2, reverted_7d: 0, cost_usd: 2, corrections: {interrupts: 2}}'
  run "$SUBJECT" effect $((T0 - 1728000)) --days 10 --compare $((T0 - 4320000)) --json
  assert_success
  run jq -c '[.compare, (.kpis[] | select(.kpi | IN("cost_per_pr", "revert_rate")) | [.kpi, .verdict, .control, .net])]' <<<"$output"
  assert_output "[\"$(date -u -d @$((T0 - 4320000)) +%FT%TZ)\",[\"revert_rate\",\"regressed\",\"flat\",\"regressed\"],[\"cost_per_pr\",\"improved\",\"improved\",\"as control\"]]"
  run "$SUBJECT" effect $((T0 - 1728000)) --compare 'not a time'
  assert_failure 2
  # a control inside the change's own windows would hold the change
  run "$SUBJECT" effect $((T0 - 1728000)) --days 10 --compare $((T0 - 1296000))
  assert_failure 2
  assert_output --partial "10 days or more from the change"
}

@test "kpi: rework reads the lagged cohort, PRs observed a whole window after merge, humans only" {
  kpi_setup
  # candidate 7d window: sessions that ended in (T0-14d, T0-7d]; w1 counts, w2's PR was seen too early, w3 is too new
  out_row game '{session_id: "w1", project: "game", updated_epoch: ($t - 691200), prs: [{rework: {seen_days: 8, candidate: true, verified: true}}, {rework: {seen_days: 8, candidate: false, verified: false}}]}'
  out_row game '{session_id: "w2", project: "game", updated_epoch: ($t - 691200), prs: [{rework: {seen_days: 3, candidate: true, verified: false}}]}'
  out_row game '{session_id: "w3", project: "game", updated_epoch: ($t - 172800), prs: [{rework: {seen_days: 7, candidate: true, verified: false}}]}'
  out_row game '{session_id: "wr", project: "game", runner: true, updated_epoch: ($t - 691200), prs: [{rework: {seen_days: 8, candidate: true, verified: true}}]}'
  # verified 7d window: (T0-37d, T0-30d]; v1's verified PR is no candidate (its fix came after 7 days)
  out_row game '{session_id: "v1", project: "game", updated_epoch: ($t - 2678400), prs: [{rework: {seen_days: 31, candidate: false, verified: true}}, {rework: {seen_days: 31, candidate: true, verified: false}}, {number: 9}]}'
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '[.rework_candidate_7d["7d"], .rework_candidate_7d["28d"], .rework_verified_30d["7d"], .rework_verified_30d["28d"]]' <<<"$output"
  assert_output '[0.5,0.5,0.5,0.5]'
}

# tok_day <days before T0> <jq object>: one nightly token-usage snapshot for that local day
tok_day() {
  mkdir -p "$HOME/.agent/token-usage"
  local d; d=$(date -d "@$((T0 - $1 * 86400))" +%F)
  jq -n --arg d "$d" "{date: \$d} + $2" > "$HOME/.agent/token-usage/$d.json"
}

tok_fixture() {
  local i
  for i in 1 2 4 5 6 7 8 9 10; do   # after the change at T0 - 10d, and the 7d window
    tok_day $i '{merged_prs: 10, compactions: 2, by_kind: {a: {sessions: 4}}, context_split: {start: 400}, start_context_median: 44000,
      hand_to_compact: {prompts: [3, 4, 5], responses: [90, 100, 200]},
      totals: {responses: 1000, context: 1000, cache_write: 10, tool_chars: 200, tool_calls: 100},
      reads: {reads: 100, locate_then_read: 52, reread_same_lines: 10}, hub_opens: {sessions: 50, opened: 1}}'
  done
  # burn failed that day: its responses never reach a per-PR KPI
  tok_day 3 '{merged_prs: null, start_context_median: null, totals: {responses: 99999, context: 0}}'
  for i in 11 12 13 14 15; do       # before the change; no context split yet
    tok_day $i '{merged_prs: 10, compactions: 2, by_kind: {a: {sessions: 4}}, start_context_median: 50000,
      hand_to_compact: {prompts: [2], responses: [80]},
      totals: {responses: 1000, context: 1000, cache_write: 10, tool_chars: 300, tool_calls: 100},
      reads: {reads: 100, locate_then_read: 50, reread_same_lines: 5}}'
  done
}

@test "kpi: the token KPIs are sums over the nightly snapshots of the window's days" {
  kpi_setup; tok_fixture
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '[.responses_per_merged_pr, .context_per_merged_pr, .tool_chars_per_call, .locate_read_share, .reread_share,
              .hub_open_share, .cache_write_share, .start_share, .compactions_per_session, .start_context_median,
              .hand_prompts_to_compact, .hand_responses_to_compact] | map(.["7d"])' <<<"$output"
  # the hand medians pool every listed session of the window's days, the day burn failed (no list) adds none
  assert_output '[100,100,2,0.52,0.1,0.02,0.01,0.4,0.5,44000,4,100]'
}

@test "kpi: a token-usage snapshot that does not parse drops its own day alone, and a null over it says unread (ar-10952)" {
  kpi_setup; tok_fixture
  local d; d=$(date -d "@$((T0 - 6 * 86400))" +%F)
  echo '{torn' > "$HOME/.agent/token-usage/$d.json"
  run "$SUBJECT" kpi --json
  assert_success
  assert_equal "$(jq -c '[.responses_per_merged_pr, .start_context_median] | map(.["7d"])' <<<"$output")" '[100,44000]'
  # the torn day and an empty one are all there is
  rm "$HOME"/.agent/token-usage/*.json
  echo '{torn' > "$HOME/.agent/token-usage/$d.json"
  : > "$HOME/.agent/token-usage/$(date -d "@$((T0 - 5 * 86400))" +%F).json"
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -r .responses_per_merged_pr.why <<<"$output")" '7d, 28d: unread: 2 token-usage snapshot(s); no token-usage snapshot'
  # a folder that does not list (a file here, since root lists any folder) is unread too
  rm -r "$HOME/.agent/token-usage"; : > "$HOME/.agent/token-usage"
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -r .responses_per_merged_pr.why <<<"$output")" '7d, 28d: unread: the token-usage folder; no token-usage snapshot'
  # negative control: no file at all is no snapshot, not a failed read
  rm "$HOME/.agent/token-usage"
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -r .responses_per_merged_pr.why <<<"$output")" '7d, 28d: no token-usage snapshot'
}

@test "effect: a token lever gets a verdict from the snapshots before and after it" {
  kpi_setup; tok_fixture
  run "$SUBJECT" effect $((T0 - 864000)) --days 5 --json
  assert_success
  run jq -c '[.kpis[] | select(.kpi | IN("responses_per_merged_pr", "tool_chars_per_call", "locate_read_share", "reread_share", "start_share", "start_context_median", "hand_prompts_to_compact")) | [.kpi, .before, .after, .verdict]]' <<<"$output"
  assert_output '[["responses_per_merged_pr",100,100,"flat"],["tool_chars_per_call",3,2,"improved"],["locate_read_share",0.5,0.52,"flat"],["reread_share",0.05,0.1,"regressed"],["start_share",null,0.4,"-"],["start_context_median",50000,44000,"improved"],["hand_prompts_to_compact",2,4,"improved"]]'
}

@test "retro check: a claimed token KPI gets its verdict like any other" {
  kpi_setup; tok_fixture
  claim ar-7 locate_read_share 0.6 max 0.35 20
  closed '{id: "ar-7", action: "done", why: "pr:991", ts: ago(15)}'
  run "$SUBJECT_TRIAGE" retro
  assert_success
  run jq -c 'select(.type == "verdict") | [.subject, .kpi, .verdict, .from, .after]' "$FLEET_BENCH_DIR/effect.jsonl"
  assert_output '["ar-7","locate_read_share","improved",0.6,0.52]'
}

@test "effect: a PR is read as its merge time; an unmerged PR or a bare number is refused" {
  kpi_setup
  out_row game '{session_id: "b1", project: "game", updated_epoch: ($t - 2160000), prs_merged: 2, cost_usd: 10}'
  out_row game '{session_id: "a1", project: "game", updated_epoch: ($t - 1296000), prs_merged: 2, cost_usd: 2}'
  GHLOG="$SANDBOX/gh.log"; MERGED=$(date -u -d @$((T0 - 1728000)) +%FT%TZ)
  gh_script "$(printf 'echo "$*" >> %q\n[ "$5" = o/r ] && echo %q\nexit 0' "$GHLOG" "$MERGED")"
  run "$SUBJECT" effect 'o/r#7' --days 10 --json
  assert_success
  run jq -c '[.ref, (.kpis[] | select(.kpi == "cost_per_pr") | .verdict)]' <<<"$output"
  assert_output '["o/r#7","improved"]'
  run grep -c 'pr view 7 -R o/r' "$GHLOG"
  assert_output 1
  run "$SUBJECT" effect 'x/y#7'
  assert_failure 1
  assert_output --partial 'not merged'
  run "$SUBJECT" effect 7
  assert_failure 2
  assert_output --partial 'owner/repo#7'
}

@test "kpi: runners_bad counts FAILED or STALLED scheduled runners, not off, hand-fired or retired ones" {
  kpi_setup
  printf "NAME=alpha\nSCHEDULE='*-*-* 03:00'\n" > "$LEDGER_CONF_DIR/alpha.conf"
  printf 'NAME=beta\nSCHEDULE=hourly\nENABLED=no\n' > "$LEDGER_CONF_DIR/beta.conf"
  printf 'NAME=gamma\nAUTOSTART=yes\n' > "$LEDGER_CONF_DIR/gamma.conf"
  printf "NAME=delta\nSCHEDULE=''\n" > "$LEDGER_CONF_DIR/delta.conf"
  for n in alpha beta gamma delta gone; do mkdir -p "$AGENTCTL_STATE_DIR/$n"; done
  printf STALLED > "$AGENTCTL_STATE_DIR/delta/last-outcome"    # like wave: on, never scheduled
  printf STALLED > "$AGENTCTL_STATE_DIR/alpha/last-outcome"    # no newline, like proof_report
  printf FAILED > "$AGENTCTL_STATE_DIR/beta/last-outcome"
  printf WORKED > "$AGENTCTL_STATE_DIR/gamma/last-outcome"
  printf FAILED > "$AGENTCTL_STATE_DIR/gone/last-outcome"
  echo runners_bad_max=0 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" kpi
  assert_line '| runners_bad (now) | 1 | - | max 0 | past |'
}

@test "kpi: failed_unexplained counts the last 24h of failures with no reason, not reasoned or older ones" {
  kpi_setup
  mkdir -p "$AGENTCTL_STATE_DIR/alpha" "$AGENTCTL_STATE_DIR/beta"
  at() { date -d "@$((T0 - $1))" -Is; }
  {
    echo "[$(at 60)] outcome=FAILED why: unrecorded"
    echo "[$(at 120)] outcome=STALLED 3 left why: unrecorded"
    echo "[$(at 180)] outcome=FAILED why: route: the model returned no answer block"
    echo "[$(at 240)] outcome=WORKED routed 4"
    echo "[$(at 90000)] outcome=FAILED why: unrecorded"
  } > "$AGENTCTL_STATE_DIR/alpha/activity.log"
  echo "[$(at 300)] outcome=BLOCKED budget: day why: unrecorded" > "$AGENTCTL_STATE_DIR/beta/activity.log"
  echo failed_unexplained_max=0 >> "$KPI_THRESHOLDS"
  BENCH_NOW=$T0 run "$SUBJECT" kpi
  assert_line '| failed_unexplained (now) | 3 | - | max 0 | past |'
}

@test "kpi: interrupts_per_day holds when sessions go up 4x and the count is flat (negative control)" {
  kpi_setup; mkdir -p "$FLEET_BENCH_DIR"
  out_row game '{session_id: "h1", project: "game", updated_epoch: ($t - 86400), prs_merged: 1, corrections: {interrupts: 7}}'
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -c '[.sessions["7d"], .interrupts_per_day["7d"]]' <<<"$output")" '[1,1]'
  local i
  for i in 2 3 4; do out_row game "{session_id: \"h$i\", project: \"game\", updated_epoch: (\$t - 86400), prs_merged: 1, corrections: {interrupts: 0}}"; done
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -c '[.sessions["7d"], .interrupts_per_day["7d"]]' <<<"$output")" '[4,1]'
}

@test "kpi: merged_prs counts claimed PRs by merge time; an unclaimed row or one past the window does not" {
  kpi_setup; mkdir -p "$FLEET_BENCH_DIR"
  ci_row '{repo: "o/r", number: 1, session_id: "h1", merged_epoch: ($t - 86400), ci_red: 0}'
  ci_row '{repo: "o/r", number: 2, session_id: "r1", merged_epoch: ($t - 86400), ci_red: 0}'
  ci_row '{repo: "o/r", number: 3, merged_epoch: ($t - 86400), ci_red: 0}'
  ci_row '{repo: "o/r", number: 4, session_id: "h1", merged_epoch: ($t - 864000), ci_red: 0}'
  ci_row '{repo: "o/r", number: 5, session_id: "h1", merged_epoch: ($t - 3456000), ci_red: 0}'
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -c '.merged_prs | [.["7d"], .["28d"]]' <<<"$output")" '[2,3]'
}

@test "kpi: merged_prs counts a PR two sessions claimed once, and the same number in another repo apart" {
  kpi_setup; mkdir -p "$FLEET_BENCH_DIR"
  ci_row '{repo: "o/r", number: 1, session_id: "h1", merged_epoch: ($t - 86400), ci_red: 0}'
  ci_row '{repo: "o/r", number: 1, session_id: "h2", merged_epoch: ($t - 86400), ci_red: 0}'
  ci_row '{repo: "o/other", number: 1, session_id: "h1", merged_epoch: ($t - 86400), ci_red: 0}'
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -c '.merged_prs["7d"]' <<<"$output")" '2'
}

@test "kpi --vitals: a malformed BENCH_VITALS drops the bad token and keeps the rest" {
  kpi_setup; kpi_fixture
  BENCH_VITALS='  q1=revert_rate   junk
q2=sessions =x y= ' run "$SUBJECT" kpi --vitals --json
  assert_success
  assert_equal "$(jq -c 'map([.question, .kpi])' <<<"$output")" '[["q1","revert_rate"],["q2","sessions"]]'
  BENCH_VITALS='junk' run "$SUBJECT" kpi --vitals --json
  assert_success
  assert_equal "$output" '[]'
}

@test "kpi --vitals: the BENCH_VITALS rows in order, an unknown key stays a row, and it takes no other mode" {
  kpi_setup; kpi_fixture
  BENCH_VITALS='q1=revert_rate,nope q2=sessions' run "$SUBJECT" kpi --vitals
  assert_success
  assert_line --index 0 '| Question | KPI | 7d | 28d | threshold | status |'
  assert_line --index 2 '| q1 | revert_rate | 0.25 | 0.2 | max 0.1 | past |'
  assert_line --index 3 '| q1 | nope | - | - | - | - |'
  assert_line --index 4 '| q2 | sessions | 1 | 2 | - | - |'
  BENCH_VITALS='q1=revert_rate' run "$SUBJECT" kpi --vitals --json
  assert_equal "$(jq -c '[.[] | [.question, .kpi, .["7d"], .status]]' <<<"$output")" '[["q1","revert_rate",0.25,"past"]]'
  run "$SUBJECT" kpi --vitals --trend 2
  assert_failure 2
  run "$SUBJECT" kpi --vitals --check
  assert_failure 2
}

@test "kpi --vitals: the default list names only keys kpi_json carries, four questions" {
  kpi_setup; kpi_fixture
  run "$SUBJECT" kpi --json
  local all=$output
  run "$SUBJECT" kpi --vitals --json
  assert_success
  assert_equal "$(jq -c 'map(.question) | unique | length' <<<"$output")" 4
  assert_equal "$(jq -c --argjson all "$all" 'map(select(.kpi as $k | $all | has($k) | not) | .kpi)' <<<"$output")" '[]'
}

@test "scorecard opens with Vitals, above the KPI table, and the gauge lists the same rows with no value of its own" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  "$SUBJECT" scorecard
  run grep -m2 '^## ' "$BENCH_SCORECARD_DIR/latest.md"
  assert_line --index 0 '## Vitals'
  assert_line --index 1 '## KPIs'
  run grep -c '^| you | buzzes_per_day ' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output 1
  source "$SUBJECT_SRC"
  BENCH_VITALS='q1=revert_rate q2=sessions,nope' run bench_prom "$T0" '{"steps": []}'
  assert_line 'agent_bench_vital{question="q1",kpi="revert_rate"} 0'
  assert_line 'agent_bench_vital{question="q2",kpi="sessions"} 1'
  assert_line 'agent_bench_vital{question="q2",kpi="nope"} 2'
}

@test "kpi: points_per_pr is Claude points over Claude landed PRs; other kinds and unread points stay out" {
  kpi_setup; sources_fixture
  {
    echo '{"slug":"a","account":"main","status":"ok","pr":"o/r#1","outcome":"landed"}'
    echo '{"slug":"b","account":".claude-bnb","status":"ok","pr":"o/r#2","outcome":"landed"}'
    echo '{"slug":"c","status":"ok","pr":"o/r#3","sessions":"s1","outcome":"landed"}'
    echo '{"slug":"d","agent":"lazer-reserve","status":"ok","pr":"o/r#4","outcome":"landed"}'
  } > "$ITEMS"
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -c '.points_per_pr["7d"]' <<<"$output")" 4.67
  # no landed PR is nothing to measure; a done listing that failed is a read, never a 0
  cp "$ITEMS" "$ITEMS.landed"; : > "$ITEMS"
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -r .points_per_pr.why <<<"$output")" '7d: no landed PR from a Claude source; 28d: counted at this run, no window'
  mv "$ITEMS.landed" "$ITEMS"
  BENCH_DONE_ITEMS_CMD=false run "$SUBJECT" kpi --json
  assert_equal "$(jq -r .points_per_pr.why <<<"$output")" '7d: unread: no value and no reason from its count in fleet-bench ledger; 28d: counted at this run, no window'
  stub_vm 'exit 7'
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -c '.points_per_pr["7d"]' <<<"$output")" null
}

@test "kpi: no thresholds file leaves the status -" {
  kpi_setup; kpi_fixture
  rm "$KPI_THRESHOLDS"
  run "$SUBJECT" kpi
  assert_success
  assert_line '| revert_rate | 0.25 | 0.2 | - | - |'
}

@test "kpi: canary runs score pass rate, cost, minutes and turns from their outcome rows, and canary sessions leave the human KPIs" {
  kpi_setup; kpi_fixture
  out_row game '{session_id: "c1", project: "game", updated_epoch: ($t - 86400), prs_merged: 0, cost_usd: 3, duration_s: 600, activity: {api_messages: 40}}'
  out_row game '{session_id: "c2", project: "game", updated_epoch: ($t - 864000), prs_merged: 0, cost_usd: 5, duration_s: 1200, activity: {api_messages: 60}}'
  jq -cn --argjson t "$T0" '{epoch: ($t - 86000), run: "a", id: "greet", session_id: "c1", pass: true}, {epoch: ($t - 863000), run: "b", id: "greet", session_id: "c2", pass: false}' \
    > "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '[.sessions, .merged_prs, .canary_runs, .canary_pass_rate, .canary_cost_per_task, .canary_min_per_task, .canary_turns_per_task] | map([.["7d"], .["28d"]])' <<<"$output"
  assert_output '[[1,2],[2,3],[1,2],[1,0.5],[3,4],[10,15],[40,50]]'
  run "$SUBJECT" kpi --trend 2 --json
  run jq -sc 'map(.canary_runs)' <<<"$output"
  assert_output '[0,1]'
}

@test "sizes: work minutes per row size from the item's row on its roadmap, calibrated at BENCH_SIZES_MIN, and cycle time per kind" {
  export ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub BENCH_ROADMAP_CMD=roadmap-stub
  printf '#!/usr/bin/env bash\n[ "$1" = --keys ] && shift 2; [ "$1" = --since ] && echo "$2" > "%s.since" && cat "%s"\n' "$ITEMS" "$ITEMS" > "$SANDBOX/bin/done-stub"
  # two projects' roadmaps; ar-9 is unsized, ar-4 sits in an older version
  cat > "$SANDBOX/bin/roadmap-stub" <<'STUB'
#!/usr/bin/env bash
[ "$2" = --json ] || exit 9
case "$1" in
  ar) echo '[{"version":"v2","rows":[{"id":"ar-1","size":"s","weight":1,"kind":"fix"},{"id":"ar-2","size":"s","weight":1,"kind":"feat"},{"id":"ar-3","size":"m","weight":3,"kind":"feat"},{"id":"ar-9","size":"","weight":1,"kind":"docs"}]},{"version":"v1","rows":[{"id":"ar-4","size":"m","weight":3,"kind":"feat"}]}]' ;;
  game) echo '[{"version":"v1","rows":[{"id":"g-1","size":"l","weight":8,"kind":"perf"}]}]' ;;
  *) exit 1 ;;
esac
STUB
  chmod +x "$SANDBOX/bin/done-stub" "$SANDBOX/bin/roadmap-stub"
  iso() { date -u -d "@$1" +%FT%TZ; }
  item() {  # slug row work status queued-ago-h started-ago-h finished-ago-h [type]
    jq -cn --arg s "$1" --arg r "$2" --arg w "$3" --arg st "$4" --arg q "$(iso $((T0 - $5 * 3600)))" \
      --arg b "$(iso $((T0 - $6 * 3600)))" --arg f "$(iso $((T0 - $7 * 3600)))" --arg t "${8:-}" \
      '{slug: $s, status: $st, queued: $q, started: $b, finished: $f, pr: (if $st == "ok" then "o/r#1" else null end),
        outcome: ({ok: "landed", failed: "failed", cancelled: "cancelled"}[$st])}
       + (if $r == "" then {} else {row: $r} end) + (if $w == "" then {} else {work_min: $w} end) + (if $t == "" then {} else {type: $t} end)'
  }
  {
    for _ in 1 2 3 4 5; do   # ten of size s and ten of size m, the fewest a size is calibrated on
      item a ar:ar-1 10 ok 5 4 2
      item b ar:ar-2 30 ok 5 4 3
      item c ar:ar-3 60 ok 9 6 1
      item d ar:ar-4 90 failed 9 8 2
    done
    item e game:g-1 200 ok 9 8 1
    item f ar:ar-9 15 ok 3 2 1
    item g "" 5 ok 3 2 1 research
    item h ar:ar-1 999 cancelled 3 2 1
    item i ar:ar-2 "" ok 3 2 1
    item j ar:ar-2 7 ok 900 899 898
  } > "$ITEMS"
  run env BENCH_NOW=$T0 "$SUBJECT" sizes --json
  assert_success
  [ "$(cat "$ITEMS.since")" = "$(date -d "@$((T0 - 28 * 86400))" +%F)" ]
  # s: 10 and 30 (the cancelled 999 and the item past the window left out); m: 60 and 90, failed included
  assert_equal "$(jq -c '[.sizes[] | [.size, .n, .calibrated, .work_p50, .work_p75, .per_point, .measured_weight]]' <<<"$output")" \
    '[["s",10,true,10,30,10,1],["m",10,true,60,90,20,6],["l",1,false,200,200,null,null]]'
  assert_equal "$(jq -c '[.base, .unsized, .min_n, .days]' <<<"$output")" '["s",2,10,28]'
  # kinds: the row's kind, the item's own type with no row; i has no work_min but still has a cycle
  assert_equal "$(jq -c '[.kinds[] | [.kind, .done, .landed, .work_p50, .cycle_p50_h, .lead_p50_h]]' <<<"$output")" \
    '[["feat",16,11,60,5,7],["fix",5,5,10,2,3],["docs",1,1,15,1,2],["perf",1,1,200,7,8],["research",1,1,5,1,2]]'
  run env BENCH_NOW=$T0 "$SUBJECT" sizes
  assert_success
  assert_line '| m | 3 | 10 | 60 | 90 | 20 | 6 |'
  assert_line '| l | 8 | 1 | - | - | - | too few (1 of 10) |'
  assert_line '- base size: s; items with work_min and no sized row: 2'
  assert_line '| feat | 16 | 11 | 60 | 5 | 6 | 7 |'
  run "$SUBJECT" sizes --bogus
  assert_failure 2
  run env BENCH_DONE_ITEMS_CMD=false "$SUBJECT" sizes
  assert_failure 1
  # the scorecard section names an unreadable queue only for that; another failure shows its own error
  source "$SUBJECT_SRC"
  BENCH_DONE_ITEMS_CMD=false run sizes_section "$T0"
  assert_line '- sizes: ? (the done queue items are unreadable)'
  echo '"not an object"' >> "$ITEMS"
  run sizes_section "$T0"
  assert_line '- sizes: ? (fleet-bench store sizes failed, exit 1)'
  assert_line --partial 'a done item that is not an object'
}

@test "sizes --check: median work by #pts band over BENCH_BANDS_DAYS of closes, exit 1 when l is not slower than m or m not slower than s" {
  export ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub BENCH_ROADMAP_CMD=roadmap-stub
  printf '#!/usr/bin/env bash\n[ "$1" = --keys ] && shift 2; [ "$1" = --since ] && echo "$2" > "%s.since" && cat "%s"\n' "$ITEMS" "$ITEMS" > "$SANDBOX/bin/done-stub"
  printf '#!/usr/bin/env bash\necho %s\n' \
    "'[{\"rows\":[{\"id\":\"ar-1\",\"size\":\"s\",\"weight\":1,\"pts\":1},{\"id\":\"ar-2\",\"size\":\"m\",\"weight\":5,\"pts\":5},{\"id\":\"ar-3\",\"size\":\"l\",\"weight\":8,\"pts\":8},{\"id\":\"ar-4\",\"size\":\"s\",\"weight\":1,\"pts\":null}]}]'" \
    > "$SANDBOX/bin/roadmap-stub"
  chmod +x "$SANDBOX/bin/done-stub" "$SANDBOX/bin/roadmap-stub"
  items() {  # <row>:<work>:<finished hours ago>[:<status>] ..., each five times, so two are the ten a band needs
    local a
    for a in "$@" "$@" "$@" "$@" "$@"; do
      IFS=: read -r r w h st <<<"$a"
      jq -cn --arg r "ar:$r" --arg w "$w" --arg st "${st:-ok}" --arg f "$(date -u -d "@$((T0 - h * 3600))" +%FT%TZ)" \
        '{slug: "x", status: $st, row: $r, work_min: $w, started: $f, finished: $f}'
    done > "$ITEMS"
  }
  # climbs: s 10, m 30, l 90; ar-4 has a #size/s and no #pts, so its slow closes are not in s; the l item 8 days back is outside the 7-day window, and failed
  # closes are not among the ok closes the size rubric's minutes came from
  items ar-1:10:1 ar-1:10:2 ar-2:30:1 ar-2:30:2 ar-3:90:1 ar-3:90:2 ar-3:5:192 ar-3:1:1:failed ar-3:1:2:failed ar-4:500:1 ar-4:500:2 ar-4:500:3
  run env BENCH_NOW=$T0 "$SUBJECT" sizes --check
  assert_success
  assert_output '- work p50 by #pts band, last 7d of closes: s 10 min (10), m 30 min (10), l 90 min (10): climbs'
  # one read covers both windows, the size table's 28 days and the bands' 7
  [ "$(cat "$ITEMS.since")" = "$(date -d "@$((T0 - 28 * 86400))" +%F)" ]
  # m no slower than s, l faster than m
  items ar-1:30:1 ar-1:30:2 ar-2:30:1 ar-2:30:2 ar-3:20:1 ar-3:20:2
  run env BENCH_NOW=$T0 "$SUBJECT" sizes --check
  assert_failure 1
  assert_output --partial 'inverted, m not slower than s, l not slower than m'
  run env BENCH_NOW=$T0 "$SUBJECT" sizes --json
  assert_equal "$(jq -c '.bands | [.status, .s.p50, .m.p50, .l.p50, .days]' <<<"$output")" '["inverted",30,30,20,7]'
  run env BENCH_NOW=$T0 "$SUBJECT" sizes
  assert_line '- work p50 by #pts band, last 7d of closes: s 30 min (10), m 30 min (10), l 20 min (10): inverted, m not slower than s, l not slower than m'
  # a band under BENCH_SIZES_MIN items orders nothing, so it does not trip
  items ar-1:10:1 ar-1:10:2 ar-2:30:1 ar-2:30:2 ar-3:20:1
  run env BENCH_NOW=$T0 "$SUBJECT" sizes --check
  assert_success
  assert_output --partial 's 10 min (10), m 30 min (10), l 20 min (5): too few to order l (under 10)'
  # but it does not hide an inversion between the two bands that have the items
  items ar-1:30:1 ar-1:30:2 ar-2:10:1 ar-2:10:2 ar-3:20:1
  run env BENCH_NOW=$T0 "$SUBJECT" sizes --check
  assert_failure 1
  assert_output --partial 'l 20 min (5): inverted, m not slower than s; too few to order l (under 10)'
  # a roadmap with no pts key on any row (a notes binary from before it) is unreadable, never a quiet week
  printf '#!/usr/bin/env bash\necho %s\n' "'[{\"rows\":[{\"id\":\"ar-1\",\"size\":\"s\",\"weight\":1}]}]'" > "$SANDBOX/bin/roadmap-stub"
  run env BENCH_NOW=$T0 "$SUBJECT" sizes --check
  assert_failure 2
  assert_output --partial 'unreadable, no roadmap row carries pts'
  run env BENCH_DONE_ITEMS_CMD=false BENCH_NOW=$T0 "$SUBJECT" sizes --check
  assert_failure 2
}

@test "kpi: sandboxed_lane_pct is the share of claude and codex lanes whose newest call in the window ran sandboxed" {
  kpi_setup
  export BENCH_CALLS="$SANDBOX/calls.jsonl"
  at() { date -d "@$1" +%Y-%m-%dT%H:%M:%S%:z; }
  {
    # a: sandboxed now, unsandboxed 3 days ago; b: unsandboxed; c: unsandboxed 21 days ago, sandboxed 20 days ago
    printf '{"agent":"a","harness":"claude","at":"%s"}\n' "$(at $((T0 - 3 * 86400)))"
    printf '{"agent":"a","harness":"claude","sandbox":"lane","at":"%s"}\n' "$(at $((T0 - 3600)))"
    printf '{"agent":"b","harness":"codex","at":"%s"}\n' "$(at $((T0 - 3600)))"
    printf '{"agent":"c","harness":"claude","sandbox":"lane","at":"%s"}\n' "$(at $((T0 - 20 * 86400)))"
    printf '{"agent":"c","harness":"claude","at":"%s"}\n' "$(at $((T0 - 21 * 86400)))"
    # left out: a raw-harness call (no shell), a hand call (no agent), a call after now, an unparseable time
    printf '{"agent":"d","harness":"claude","sandbox":"lane","at":"yesterday"}\n'
    printf '{"agent":"r","harness":"raw","at":"%s"}\n' "$(at $((T0 - 3600)))"
    printf '{"harness":"claude","sandbox":"lane","at":"%s"}\n' "$(at $((T0 - 3600)))"
    printf '{"agent":"b","harness":"codex","sandbox":"lane","at":"%s"}\n' "$(at $((T0 + 3600)))"
  } > "$BENCH_CALLS"
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '.sandboxed_lane_pct | [.["7d"], .["28d"]]' <<<"$output"
  assert_output '[50,66.7]'
  : > "$BENCH_CALLS"
  run "$SUBJECT" kpi
  assert_line '| sandboxed_lane_pct | - | - | - | - |'
}

# churn_fixture: agent-runtime's ingest events over the days before T0 and the dotfiles merge dates, served by a stub
churn_fixture() {
  kpi_setup
  mkdir -p "$HOME/.local/state/notes"
  export BENCH_INGEST="$HOME/.local/state/notes/ingest.jsonl" BENCH_CHURN_MERGES_CMD=merges-stub
  day() { date -d "@$((T0 - $1 * 86400))" +%F; }
  ev() { jq -cn --arg a "$1" --arg id "$2" --arg day "$3" --arg by "$4" --argjson x "${5:-null}" \
    '{action: $a, id: $id, from: "agent-runtime", lane: "agent", ts: "\($day)T10:00:00-08:00", by: $by} + ($x // {})'; }
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/merges" > "$SANDBOX/bin/merges-stub"
  chmod +x "$SANDBOX/bin/merges-stub"
}

@test "kpi: the churn rows are agent-runtime's filed against closed, reopens and session follow-ups over the complete days, null for a window longer than the record" {
  churn_fixture
  {
    ev added a1 "$(day 1)" s1 '{"origin": "plan"}'
    ev added a2 "$(day 1)" 3e2471be '{"session_id": "3e2471be-0000"}'
    ev added a3 "$(day 1)" inbox-triage '{"origin": "inbox-triage"}'
    ev done a1 "$(day 1)" s1 '{"pr": "o/r#1"}'
    ev done a2 "$(day 1)" s1 '{}'
    ev reopened a3 "$(day 1)" human '{}'
    ev added a4 "$(day 2)" s1 '{"origin": "plan"}'
    ev dropped a4 "$(day 1)" human '{}'
    ev added b1 "$(day 2)" s1 '{"origin": "plan"}'
    ev filed a1 "$(day 1)" inbox-triage '{}'
    ev settled b1 "$(day 1)" fleet-dispatch '{"why": "row un-started: item ended failed"}'
    ev added x1 "$(day 0)" s1 '{"origin": "plan"}'
    ev added c1 "$(day 10)" s1 '{"origin": "plan"}'
    ev added c2 "$(day 10)" s1 '{"origin": "plan"}'
    ev done c1 "$(day 10)" s1 '{}'
    # an item session's outbox line that inbox-triage files is that session's follow-up, never triage's (ar-10530)
    ev added "" "$(day 1)" ar-7 '{"from": "outbox", "to": "", "lane": "", "session_id": "aaaa-0", "key": "fix x one", "text": "#agent #p:agent-runtime #from/ar-7 fix(x): one"}'
    ev filed a5 "$(day 1)" inbox-triage '{"from": "outbox", "to": "agent-runtime", "text": "#agent #p:agent-runtime #from/ar-7 fix(x): one"}'
  } > "$BENCH_INGEST"
  { for n in 1 1 1 1 2 2 10 0 0 0 0 0; do day $n; done; } > "$SANDBOX/merges"
  run "$SUBJECT" kpi --json
  assert_success
  # 7d is days 1 to 7: filed a1 a2 a3 a4 b1 a5 (a1's re-file and today's x1 do not count), closed a1 a2, merges 6, one reopen, two follow-ups (a2, and a5 by its outbox line's session)
  run jq -c '[.churn_filed_per_closed, .churn_merges_per_day, .churn_reopens_per_day, .churn_followups_per_pr] | map(.["7d"])' <<<"$output"
  assert_output '[3,0.857,0.143,0.333]'
  # the record began on day 10, so 28d has no month to read: null, never the 10-day mean again (ar-10435)
  run "$SUBJECT" kpi --json
  run jq -c '[.churn_filed_per_closed, .churn_merges_per_day, .churn_reopens_per_day, .churn_followups_per_pr] | map(.["28d"])' <<<"$output"
  assert_output '[null,null,null,null]'
  # a threshold turns the row past
  echo churn_filed_per_closed_max=1 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" kpi --check '^churn_'
  assert_failure 1
  assert_output 'churn_filed_per_closed 3 (max 1)'
  # the trend carries the columns, dated like the other rows
  run "$SUBJECT" kpi --trend 2 --json
  run jq -sc 'map(.churn_filed_per_closed)' <<<"$output"
  assert_output '[null,3]'
  # a merge log that cannot be read leaves the merge rows null and the rest as they were (negative control)
  BENCH_CHURN_MERGES_CMD=false run "$SUBJECT" kpi --json
  run jq -c '[.churn_merges_per_day["7d"], .churn_followups_per_pr["7d"], .churn_filed_per_closed["7d"]]' <<<"$output"
  assert_output '[null,null,3]'
  # no chain event log reads none, never 0
  BENCH_INGEST="$SANDBOX/none" run "$SUBJECT" kpi --json
  run jq -c '.churn_filed_per_closed["7d"]' <<<"$output"
  assert_output null
}

@test "churn: --check trips only when filed exceeded closed on each of the last complete days running" {
  churn_fixture
  : > "$SANDBOX/merges"
  { for n in 1 2 3; do ev added "r$n" "$(day $n)" s1 '{"origin": "plan"}'; done; } > "$BENCH_INGEST"
  run "$SUBJECT" churn --check
  assert_failure 1
  assert_line --partial "churn $(day 3): filed 1, closed 0"
  assert_line 'churn: filed exceeded closed 3 days running'
  # one day that closed as much as it filed breaks the run (negative control)
  ev done r2 "$(day 2)" s1 '{}' >> "$BENCH_INGEST"
  run "$SUBJECT" churn --check
  assert_success
  assert_output ''
  # the table and rows: a complete day each, today so far last
  run "$SUBJECT" churn --days 3 --json
  assert_success
  run jq -sc '[length, .[-1].complete, (.[:3] | map(.filed))]' <<<"$output"
  assert_output '[4,false,[1,1,1]]'
  run "$SUBJECT" churn --days 3
  assert_line --partial "| $(day 2) | - | 1 | 1 | 0 | 0 | 0 |"
  run "$SUBJECT" churn --days 1 --json
  assert_success
  run jq -sc 'length' <<<"$output"
  assert_output 2   # one complete day and today so far: the floor of CHURN_RUN_DAYS belongs to --check alone
  BENCH_INGEST="$SANDBOX/none" run "$SUBJECT" churn --check
  assert_failure 2
  run "$SUBJECT" churn --days 0
  assert_failure 2
}

@test "churn: a row filed through the outbox (from outbox, no id, no lane) counts as filed by its #p: tag and #agent word (ar-8981)" {
  churn_fixture
  : > "$SANDBOX/merges"
  # the shape notes-cli outbox::add records: the project in the #p: tag, the row id assigned later and never logged
  out() { jq -cn --arg day "$1" --arg text "$2" --arg key "$3" \
    '{ts: "\($day)T10:00:00-08:00", action: "added", from: "outbox", to: "", lane: "", text: $text, key: $key, by: "ar-1", stage: "intake"}'; }
  {
    for n in 1 2 3; do
      out "$(day $n)" "#agent #p:agent-runtime #from/ar-1 fix(x): line $n" "fix x line $n"
      out "$(day $n)" "#P:Agent-Runtime. #AGENT fix(x): other $n <!-- id:ar-9 -->" "fix x other $n"
    done
    out "$(day 1)" "#agent #p:agent-runtime #from/ar-1 fix(x): line 1" "fix x line 1"   # the same line added again counts once
    out "$(day 1)" "#agent #p:home-config fix(x): another project" "fix x another project"
    out "$(day 1)" "#p:agent-runtime run(x): a human-lane ask" "run x a human lane ask"
    out "$(day 1)" "#agent fix(x): tags after the marker <!-- #p:agent-runtime -->" "fix x tags after the marker"
    ev done r1 "$(day 2)" s1 '{}'
  } > "$BENCH_INGEST"
  run "$SUBJECT" churn --days 3 --json
  assert_success
  run jq -sc '.[:3] | map([.filed, .closed])' <<<"$output"
  assert_output '[[2,0],[2,1],[2,0]]'
  run "$SUBJECT" churn --check
  assert_failure 1
  assert_line 'churn: filed exceeded closed 3 days running'
}

@test "churn: an outbox line triage files counts once under its row id, one dropped from the outbox never arrived, and a keyless line keys on its folded text (ar-8981)" {
  churn_fixture
  : > "$SANDBOX/merges"
  out() { jq -cn --arg day "$1" --arg text "$2" --argjson x "${3:-null}" \
    '{ts: "\($day)T10:00:00-08:00", action: "added", from: "outbox", to: "", lane: "", text: $text, by: "ar-1", stage: "intake"} + ($x // {})'; }
  {
    # triage files the line: its `filed` logs the row id and no key, so it joins the add by the folded text
    out "$(day 2)" "#agent #p:agent-runtime fix(x): filed by triage #size/s" '{"key": "fix x filed by triage"}'
    jq -cn --arg day "$(day 1)" '{ts: "\($day)T09:00:00-08:00", action: "filed", from: "outbox", to: "agent-runtime", lane: "agent", id: "ar-50", text: "#agent #p:agent-runtime fix(x): filed by triage #size/s", by: "inbox-triage"}'
    ev done ar-50 "$(day 1)" s1 '{"pr": "o/r#1"}'
    # triage turns a line away: an outbox `dropped` with no id
    out "$(day 2)" "#agent #p:agent-runtime fix(x): turned away" '{"key": "fix x turned away"}'
    jq -cn --arg day "$(day 1)" '{ts: "\($day)T09:00:00-08:00", action: "dropped", from: "outbox", to: "", lane: "", text: "#agent #p:agent-runtime fix(x): turned away", key: "fix x turned away", by: "inbox-triage"}'
    # two lines with an empty key are two lines
    out "$(day 3)" "#agent #p:agent-runtime fix(x): first keyless" '{"key": ""}'
    out "$(day 3)" "#agent #p:agent-runtime fix(x): second keyless"
  } > "$BENCH_INGEST"
  run "$SUBJECT" churn --days 3 --json
  assert_success
  run jq -sc '.[:3] | map([.filed, .closed, .dropped])' <<<"$output"
  assert_output '[[2,0,0],[0,0,0],[1,1,0]]'
}

@test "kpi: pool_busy_share is the busy share of the idle_pool pools over 7d and 28d from VictoriaMetrics; no knob reads none" {
  kpi_setup
  export BENCH_CLASSES="$SANDBOX/classes.json"
  echo '{"idle_pool": {"pools": ["unity", "heavy"], "busy_below": 0.5}}' > "$BENCH_CLASSES"
  stub_prom 'exit 7'   # Prometheus keeps about 52 h, so neither window may come from it
  stub_vm 'case "$*" in
  *cc:pool_busy*7d:10m*) echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{},\"value\":[1,\"0.21349\"]}]}}" ;;
  *cc:pool_busy*28d:10m*) echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{},\"value\":[1,\"0.5\"]}]}}" ;;
  *) exit 7 ;;
esac'
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '.pool_busy_share | [.["7d"], .["28d"]]' <<<"$output"
  assert_output '[0.213,0.5]'
  run grep -cF 'pool=~"unity|heavy"' "$SANDBOX/vm.log"
  assert_output 2
  : > "$SANDBOX/vm.log"
  echo '{torn' > "$BENCH_CLASSES"
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -r .pool_busy_share.why <<<"$output")" '7d, 28d: unread: classes.json, which names the idle pools'
  echo '{}' > "$BENCH_CLASSES"
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -r .pool_busy_share.why <<<"$output")" '7d, 28d: no idle pool is configured'
  run jq -c '.pool_busy_share | [.["7d"], .["28d"]]' <<<"$output"
  assert_output '[null,null]'
  run grep -c 'cc:pool_busy' "$SANDBOX/vm.log"
  assert_output 0
}

# close_fixture <done lines> <room lines>: the done items BENCH_DONE_ITEMS_CMD serves and the room log, times as offsets from T0;
# a room line's room (m) is its units (g) less live unless it names one; "n":true makes it null (a serve read beside launches, ar-9918).
close_fixture() {
  local iso='def iso: (. + $t) | todate;'
  jq -c --argjson t "$T0" "$iso"'{slug, mode: "oneshot", started: (.s | iso), finished: (.f | iso)}' <<<"$1" > "$SANDBOX/done.jsonl"
  jq -c --argjson t "$T0" "$iso"'{ts: (.ts | iso), runnable: .r, room: (if .n then null else (.m // ([.g - .l, 0] | max)) end), live: .l, free: ([.g - .l, 0] | max), wake: (if .w then .w + $t else null end), held: .h}' <<<"$2" > "$SANDBOX/room.jsonl"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/done.jsonl" > "$SANDBOX/bin/done-stub"; chmod +x "$SANDBOX/bin/done-stub"
  export BENCH_DONE_ITEMS_CMD=done-stub BENCH_ROOM_LOG="$SANDBOX/room.jsonl" FLEET_LEASE=true   # the room log is the lease holder's
}

@test "kpi: close_to_start_p90_s runs from the wake that opened the room to the next start, only for a close that left a start owed" {
  kpi_setup
  printf '%s\n' close_to_start_p90_s_max=60 >> "$KPI_THRESHOLDS"
  # a: ran 1000 s, closed at -3000; the line at -2990 is full, the one at -2950 has room and served a wake
  # at -2960, and c started at -2900: 60 s. b ran 100 s, under 2 min, so no close. c closed at -1000 with room
  # and work at -990 and nothing started since: counted to now, 1000 s.
  close_fixture '{"slug":"a","s":-4000,"f":-3000} {"slug":"b","s":-2000,"f":-1900} {"slug":"c","s":-2900,"f":-1000}' \
    '{"ts":-2990,"r":2,"l":5,"g":5} {"ts":-2950,"r":2,"l":4,"g":5,"w":-2960} {"ts":-1890,"r":0,"l":4,"g":5} {"ts":-990,"r":1,"l":4,"g":5}'
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '.close_to_start_p90_s | [.["7d"], .["28d"], .n]' <<<"$output"
  assert_output '[1000,1000,2]'
  run "$SUBJECT" kpi --check '^close_to_start_p90_s$'
  assert_failure 1
  assert_line 'close_to_start_p90_s 1000 (max 60)'
}

@test "kpi: close_to_start_p90_s owes a room line's closes up to its runnable items, and a close no start serves ends at the line with no work" {
  kpi_setup
  # Three closes from -3000, one line with room for 3 and 1 runnable item: only the earliest, a, is owed, and d's
  # start at -2970 serves it (30 s). d closed at -1500 with work at -1490; the work is gone at -1200 with no start: 300 s.
  # NEGATIVE CONTROL: e closed at -800 with work, but no unit free (room 0): no start owed.
  close_fixture '{"slug":"a","s":-4000,"f":-3000} {"slug":"b","s":-4000,"f":-2999} {"slug":"c","s":-4000,"f":-2998} {"slug":"d","s":-2970,"f":-1500} {"slug":"e","s":-1100,"f":-800}' \
    '{"ts":-2990,"r":1,"l":2,"g":5} {"ts":-1490,"r":1,"l":4,"g":5} {"ts":-1200,"r":0,"l":4,"g":5} {"ts":-790,"r":1,"l":2,"g":5,"m":0}'
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '.close_to_start_p90_s | [.["7d"], .["28d"], .n, .unserved]' <<<"$output"
  assert_output '[300,300,2,1]'
  # No room log: the KPI reads null, never 0.
  rm "$SANDBOX/room.jsonl"
  run "$SUBJECT" kpi --json
  run jq -c '.close_to_start_p90_s | [.["7d"], .n]' <<<"$output"
  assert_output '[null,null]'
}

# ar-9918: a serve read beside a round's launches, whose room they took whole, is no read of the room (room null). It ended
# the closes the round's own read owed 39 s on average after it, 63 of 270 on 2026-12-18, each a start about 109 s later.
@test "kpi: close_to_start_p90_s counts a close to the start that serves it past a read whose launches took its room, and unserved counts the ones a read ended" {
  kpi_setup
  # a closed at -3000 and the read at -2990 owes it (room 3, 3 runnable); a read at -2950 with a unit free has
  # room null, the launches taking it; x starts at -2850 (ran 50 s, no close of its own): 150 s from the close.
  close_fixture '{"slug":"a","s":-4000,"f":-3000} {"slug":"x","s":-2850,"f":-2800}' \
    '{"ts":-2990,"r":3,"l":4,"g":7,"m":3} {"ts":-2950,"r":3,"l":4,"g":7,"n":true} {"ts":-2700,"r":0,"l":6,"g":7}'
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '.close_to_start_p90_s | [.["7d"], .["28d"], .n, .unserved]' <<<"$output"
  assert_output '[150,150,1,0]'
  # NEGATIVE CONTROL: the same read with room 0 ends the close there, 50 s, and it is unserved.
  close_fixture '{"slug":"a","s":-4000,"f":-3000} {"slug":"x","s":-2850,"f":-2800}' \
    '{"ts":-2990,"r":3,"l":4,"g":7,"m":3} {"ts":-2950,"r":3,"l":4,"g":7,"m":0} {"ts":-2700,"r":0,"l":6,"g":7}'
  run "$SUBJECT" kpi --json
  run jq -c '.close_to_start_p90_s | [.["7d"], .["28d"], .n, .unserved]' <<<"$output"
  assert_output '[50,50,1,1]'
}

# ar-10368: a read whose every pick a hold kept writes room 0 and names the hold; the close it ends was held, not a start
# dispatch lost, and unserved counted 430 of 1166 such closes on 2026-12-22.
@test "kpi: close_to_start_p90_s counts a close a held read ended in held, not unserved; the same read with no hold is unserved" {
  kpi_setup
  # a closed at -3000 and the read at -2990 owes it; the read at -2950 has work but its picks were held (room 0, held
  # route), so it ends the close at 50 s, and x's start at -2850 is too late to serve it.
  close_fixture '{"slug":"a","s":-4000,"f":-3000} {"slug":"x","s":-2850,"f":-2800}' \
    '{"ts":-2990,"r":3,"l":4,"g":7,"m":3} {"ts":-2950,"r":3,"l":4,"g":7,"m":0,"h":"route"} {"ts":-2700,"r":0,"l":6,"g":7}'
  run "$SUBJECT" kpi --json
  assert_success
  run jq -c '.close_to_start_p90_s | [.["7d"], .n, .held, .unserved]' <<<"$output"
  assert_output '[50,1,1,0]'
  # NEGATIVE CONTROL: the same read with no hold named (an older line) counts in unserved, the p90 as it was
  close_fixture '{"slug":"a","s":-4000,"f":-3000} {"slug":"x","s":-2850,"f":-2800}' \
    '{"ts":-2990,"r":3,"l":4,"g":7,"m":3} {"ts":-2950,"r":3,"l":4,"g":7,"m":0} {"ts":-2700,"r":0,"l":6,"g":7}'
  run "$SUBJECT" kpi --json
  run jq -c '.close_to_start_p90_s | [.["7d"], .n, .held, .unserved]' <<<"$output"
  assert_output '[50,1,0,1]'
}

@test "kpi: off the lease holder close_to_start_p90_s reads null, and --check names it unreadable with rc 2, never clear" {
  kpi_setup
  printf '%s\n' close_to_start_p90_s_max=60 >> "$KPI_THRESHOLDS"
  close_fixture '{"slug":"c","s":-2900,"f":-1000}' '{"ts":-990,"r":1,"l":4,"g":5}'
  printf '#!/usr/bin/env bash\ncase $1 in held|tenure) exit 1 ;; holder) echo razer-laptop ;; esac\n' > "$SANDBOX/bin/lease-off"; chmod +x "$SANDBOX/bin/lease-off"
  # ar-10106 hops a plain kpi --json to the holder (fleet_bench_kept.bats); this test is this machine's own read, the one
  # --check and a kept refresh take, so no verb hops here (an empty value would take the := default)
  export FLEET_LEASE=lease-off BENCH_HOP_VERBS=none
  # The local room log is this machine's last tenure's: it is never counted here (ar-9136). stderr apart: prio_default's
  # hop to the stub holder fails there (fleet-hosts names it), and only stdout is the JSON. A plain or --json read off
  # the holder is the holder's kept answer over ssh (kept_hop, ar-10106); BENCH_HOLDER_HOP=1 reads this machine's own.
  BENCH_HOLDER_HOP=1 run --separate-stderr "$SUBJECT" kpi --json
  assert_success
  run jq -c '.close_to_start_p90_s | [.["7d"], .n]' <<<"$output"
  assert_output '[null,null]'
  run "$SUBJECT" kpi --check '^close_to_start_p90_s$'
  assert_failure 2
  assert_output --partial 'unreadable: close_to_start_p90_s counts the room log'
  assert_output --partial 'run the check on razer-laptop'
  # NEGATIVE CONTROL: a scope without it is untouched off the holder.
  run "$SUBJECT" kpi --check '^startup_'
  refute_output --partial unreadable
}

@test "kpi: after a lease handoff close_to_start_p90_s counts no close from the log's last tenure, whose tail still owes a start (ar-9899)" {
  kpi_setup
  # This machine held the lease, handed it off, and took it back at -3000. Its last tenure's tail: a closed at -5000
  # and the line at -4990 owes a start, then nothing (the next holder's lines are on its machine). No start follows -5000
  # here, so a would run to now (5000 s). This tenure: c closed at -1000 with work at -990 and no start since, 1000 s.
  close_fixture '{"slug":"a","s":-6000,"f":-5000} {"slug":"c","s":-6000,"f":-1000}' \
    '{"ts":-4990,"r":1,"l":4,"g":5} {"ts":-990,"r":1,"l":4,"g":5}'
  printf '#!/usr/bin/env bash\ncase $1 in tenure) echo %s ;; *) exit 0 ;; esac\n' "$(( T0 - 3000 ))" > "$SANDBOX/bin/lease-tenure"
  chmod +x "$SANDBOX/bin/lease-tenure"
  export FLEET_LEASE=lease-tenure
  run "$SUBJECT" kpi --json
  assert_success
  # 7d counts the tenure's closes, c alone; 28d starts before a tenure of under an hour, so it reads null (ar-10435).
  run jq -c '.close_to_start_p90_s | [.["7d"], .["28d"], .n]' <<<"$output"
  assert_output '[1000,null,1]'
  # A 3-day tenure holds a and c: 7d reads them both, 28d stays null.
  printf '#!/usr/bin/env bash\ncase $1 in tenure) echo %s ;; *) exit 0 ;; esac\n' "$(( T0 - 3 * 86400 ))" > "$SANDBOX/bin/lease-tenure"
  run "$SUBJECT" kpi --json
  run jq -c '.close_to_start_p90_s | [.["7d"], .["28d"], .n]' <<<"$output"
  assert_output '[5000,null,2]'
  # NEGATIVE CONTROL: with no tenure read (a holder that never wrote since-fleet) both closes count, a's to now.
  export FLEET_LEASE=true
  run "$SUBJECT" kpi --json
  run jq -c '.close_to_start_p90_s | [.["7d"], .n]' <<<"$output"
  assert_output '[5000,2]'
}
