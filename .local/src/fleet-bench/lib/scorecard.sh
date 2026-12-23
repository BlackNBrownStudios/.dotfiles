# shellcheck shell=bash
# fleet-bench lib/scorecard.sh: The daily scorecard and its own sections: the scorecard, headline, sessions, stats and bottleneck subcommands, with time, depth, session-time, ledger and wakes sections.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# in_window <file> <epoch field> <now> [since] -> the file's rows whose field falls since
# <since> (default: the window)
in_window() {
  [ -s "$1" ] || return 0
  # bounded: a number, flag or timestamp
  jq -c --arg f "$2" --argjson since "${4:-$(( $3 - BENCH_WINDOW_H * 3600 ))}" 'select(.[$f] >= $since)' "$1"
}

# ci_window <now> [since] -> the same rows, merged in the window
ci_window() { in_window "$CI" merged_epoch "$@" | bench_store claimed; }

cmd_headline() {
  local t; t=$(now)
  has_progress || { echo "bench: no samples yet"; return 0; }
  bench_store headline --win "$BENCH_WINDOW_H" --stats <(window_stats "$t") --scores <(in_window "$SCORES" done_epoch "$t") \
    --ci <(ci_window "$t")
}


# prom_map <label> <promql> <epoch> -> {label value: number}; rc 1 when unreadable. A recorded
# series can only answer instant lookups, so a replay has no answer to these.
prom_map() {
  [ -z "${BENCH_PROM_TSV:-}" ] || return 1
  prom_q "$2" "$3" | jq -c --arg l "$1" '[.data.result[] | {key: (.metric[$l] // "-"), value: (.value[1] | tonumber)}] | from_entries'
}

# A job GitHub's own runners took keeps the kind it would have on ours (the exporter's hosted_kind), so
# its wait would read as that pool's: on 2026-12-15, 561 of personal's 715 job-hours were GitHub's
# queue at the Team plan's 60 concurrent jobs. hosted="true" series are their own pool, github-hosted
# (ar-9841): the exporter's hosted label, "true" or "false" as on github_jobs_finished (home-config
# apps/github-runner-exporter). It stays in the Bottlenecks rows: GitHub's queue slows merges too,
# and a plan or routing change is the human's capacity call. label_replace's arguments, for every pool query.
POOL_HOSTED='"pool", "github-hosted", "hosted", "true"'

# pool_top <epoch> -> {pool: {what: "<repo> <workflow>", h}}: each pool's workflow whose finished jobs
# waited the most job-hours over the last 24h; rc 1 when unreadable, as prom_map.
pool_top() {
  [ -z "${BENCH_PROM_TSV:-}" ] || return 1
  prom_q "topk by (pool) (1, label_replace($W (github_job_queue_seconds_sum{workflow!=\"\"}), $POOL_HOSTED))" "$1" |
    jq -c '[.data.result[] | select(.metric.pool and .metric.repo) | {key: .metric.pool, value: {what: "\(.metric.repo) \(.metric.workflow)", h: (.value[1] | tonumber / 3600)}}] | from_entries'
}

# spend_by_session <now> -> {session id: dollars in the window}, the fleet cost's session rows (billed
# where a session reports cost, priced from tokens otherwise). The 24h window reads BENCH_FLEET_COST_FILE,
# the file the hub's Costs card reads, unless it is older than four of the sampler's tries
# (BENCH_FLEET_COST_EVERY_MIN); any other window asks BENCH_FLEET_COST_CMD for its own range. rc 1 when
# it cannot answer: a replay, or a cost that cannot be read.
spend_by_session() {
  [ -z "${BENCH_PROM_TSV:-}" ] || return 1
  local rows='(.by_session // []) | map({key: .sid, value: .usd}) | from_entries'
  if [ "$BENCH_WINDOW_H" = 24 ]; then
    # bounded: arithmetic, one number
    jq -ce --argjson oldest "$(($1 - BENCH_FLEET_COST_EVERY_MIN * 240))" "select((.as_of_epoch // 0) >= \$oldest) | $rows" \
      "$BENCH_FLEET_COST_FILE" 2>/dev/null
  else
    $BENCH_FLEET_COST_CMD --since "$(date -d "@$(($1 - BENCH_WINDOW_H * 3600))" -Iseconds)" --before "$(date -d "@$1" -Iseconds)" 2>/dev/null |
      jq -ce "$rows" 2>/dev/null
  fi
}

# fleet_cost_figure -> {usd, cash, burn}: the hub Costs card's figures (whole dollars, the
# last 24h); rc 1 when hub-figure cannot read one.
fleet_cost_figure() {
  local u c b
  u=$($BENCH_HUB_FIGURE_CMD costs_headline 2>/dev/null) && c=$($BENCH_HUB_FIGURE_CMD costs_api_cash 2>/dev/null) &&
    b=$($BENCH_HUB_FIGURE_CMD costs_sub_burn 2>/dev/null) || return 1
  jq -cen --arg u "$u" --arg c "$c" --arg b "$b" '{usd: ($u | tonumber), cash: ($c | tonumber), burn: ($b | tonumber)}' 2>/dev/null
}

# session_rows <now> -> one JSON object per session in the window, most working time first:
# what `fleet-bench sessions --json` prints (day-log's Sessions table), joined to session-outcomes and the CI reds.
session_rows() {
  local t="$1" spend
  spend=$(spend_by_session "$t") || spend=null
  bench_store session-rows --stats <(window_stats "$t") --outcomes <(outcomes_by_session '{prs_merged, reverted_7d, cost_usd, edits, activity, tool_errors: .hard_errors.tool_errors}') --spend <(printf '%s\n' "$spend") \
    --ci <(ci_window "$t")
}

cmd_sessions() {
  [ "${1:-}" = --json ] || { echo "usage: fleet-bench sessions --json" >&2; return 2; }
  has_progress || return 0
  session_rows "$(now)"
}

# bench_stats --json [--since E] -> one JSON object per session sampled or merging a PR since E
# (default: all of it): its whole life from this bench's two stores, the progress samples and
# pr-ci. merged is null on a session with no merged PR in pr-ci, and sampled is false on one
# the sampler never saw. session-outcomes keeps each row as its own row's delivery.
bench_stats() {
  local json=0 since=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1 ;;
      --since) since="${2:-}"; shift ;;
      *) json=0; break ;;
    esac
    shift
  done
  { [ "$json" = 1 ] && [[ "$since" =~ ^[0-9]+$ ]]; } || { echo "usage: fleet-bench stats --json [--since <epoch>]" >&2; return 2; }
  bench_store bench-stats --stats <(has_progress && window_stats "$(now)" "$since") --ci <(ci_window 0 "$since")
}

cmd_scorecard() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_scorecard "$@"; return; }
  local t day out counts kpis PAR PAR_PIDS SOURCE_ATTR_JSON=""
  t=$(now); day=$(date -d "@$t" +%F)
  has_progress || { say "no samples yet"; return 1; }
  mkdir -p "$BENCH_SCORECARD_DIR" || return 1
  out="$BENCH_SCORECARD_DIR/$day.md"
  SOURCE_ATTR_JSON=$(source_attr "$t")   # counts, models and sources all read it: one status probe, one VictoriaMetrics read
  par_open || return 1
  par_go counts ledger_now
  par_go live kpi_live "$t"
  par_wait
  counts=$(cat "$PAR/counts")
  kpis=$(kpi_json "$t" "$counts" "$(cat "$PAR/live")")
  {
    echo "# Fleet bench, $day"
    echo
    echo "$(BENCH_NOW=$t cmd_headline)."
    echo
    echo "## Vitals"
    echo
    vitals_table "$kpis"
    echo
    echo "## KPIs"
    echo
    echo "Human sessions by when session-outcomes last saw them; (now) is a count taken at this run. Thresholds: $KPI_THRESHOLDS. \`fleet-triage improve\` names one past it at a time; retro files none."
    echo
    kpi_table "$kpis"
    echo
    forecast_section "$t"
    echo
    wakes_lines
    report_line "$BENCH_TOKENS_CMD" tokens
    report_line "$BENCH_WEEK_CMD" week
    report_line "$BENCH_COMMS_CMD line" comms
    echo
    bottleneck_section "$t"
    echo
    time_section "$t"
    echo
    queue_section "$t"
    echo
    epics_section "$t"
    echo
    windows_section
    echo
    models_section "$t"
    echo
    trainee_section "$t"
    echo
    sources_section "$t"
    echo
    "$SPLIT_BIN/fleet-bench" canary section lanes
    echo
    "$SPLIT_BIN/fleet-bench" canary section matrix
    echo
    sizes_section "$t"
    echo
    bench_store sections-section --now "$t"
    echo
    depth_section "$t"
    echo
    session_time_section "$t"
    echo
    echo "## ETA accuracy"
    echo
    echo "Error is actual finish minus predicted (positive ran long). Ratio is actual over predicted duration."
    echo
    cmd_report | sed -n '/^ETA accuracy/,/^$/p' | sed '1d;/^$/d;s/^  /- /'
    echo
    echo "## Consolidation ledger"
    echo
    echo "Runners and timers may only shrink, against ~/.config/agentctl/ledger-baseline; each direct headless launch has its row in ~/.config/agentctl/PIPELINES.md."
    echo
    ledger_section "$counts"
    echo
    echo "## Rule numbers"
    echo
    echo "Each provisional rule's number, re-measured; a moved one gets a cleanup item (standards.md, the last rule)."
    echo
    bench_store rules | sed 's/^\([a-z_]*\)=/- \1: /; /^- /!s/^/- /'
  } > "$out.tmp" && mv "$out.tmp" "$out" && cp "$out" "$BENCH_SCORECARD_DIR/latest.md" || return 1
  echo "$out"
}

# forecast_section <now>: when the live work should be done and in what order, then the newest
# baseline frozen at least an hour earlier (yesterday's daily one, at the 06:45 run) against what
# happened since. Markdown bullets of the same lines forecast and vs print.
forecast_section() {
  local t="$1" f b label
  echo "## Forecast"
  echo
  echo "Every open phase scheduled from its session's newest estimate, in plan order; the slow end is the last ${BENCH_WINDOW_H}h scored ratio. Inflow and the drain come from \`fleet-bench flow\`. Formulas: the fleet-bench skill."
  echo
  if f=$(BENCH_READ_CACHE="${BENCH_READ_CACHE:-}" BENCH_NOW=$t "$SPLIT_BIN/fleet-bench" forecast 2>/dev/null); then
    sed 's/^    /  - /; t; s/^  /- /' <<<"$f"
  else
    echo "- ? the forecast could not be made (fleet-bench forecast)"
  fi
  [ -s "$FORECASTS" ] || return 0
  label=$(bench_store forecast-label --file "$FORECASTS" --now "$t")
  [ -n "$label" ] || return 0
  echo
  if b=$(BENCH_NOW=$t "$SPLIT_BIN/fleet-bench" vs "$label" 2>/dev/null); then
    sed 's/^    /  - /; t; s/^  /- /' <<<"$b"
  else
    echo "- ? baseline $label could not be compared (fleet-bench vs $label)"
  fi
}

# windows_section: per project its release window, scored against the rows it committed at
# open (`notes projects --commit`, stages.md "Release windows"): the open window so far, and the
# last cut's line from its frozen note. A project with neither is left out.
windows_section() {
  local out
  echo "## Release windows"
  echo
  echo "A window commits its open rows when it opens; a later add waits for the next window unless it comes in by the interrupt lane. Carried is a committed row still open, dropped one closed without shipping. Rules: stages.md, Release windows."
  echo
  if ! out=$(bench_read $BENCH_PROJECTS_CMD 2>/dev/null | bench_store windows --data /dev/stdin 2>/dev/null); then
    echo "- ? the projects could not be read ($BENCH_PROJECTS_CMD)"
    return 0
  fi
  # $() took the final newline; the op always prints at least one line
  printf '%s\n' "$out"
}

# epics_section <now>: per project how its epic ETAs ran (each scored against its newest frozen
# baseline), the epics scored in the window, and the open ones behind their baseline.
epics_section() {
  local t="$1" ej
  echo "## Epic ETAs"
  echo
  echo "An open epic's ETA is when its last leaf row should land, frozen when the epic is first seen and again on each scope change, then scored once every leaf has landed. Ratio is actual over predicted duration. Formulas: the fleet-bench skill."
  echo
  if ! ej=$(epics_read "$t" 2>/dev/null); then
    echo "- ? the epics could not be read (fleet-bench epics)"
    return 0
  fi
  bench_store epics --data <(printf '%s\n' "$ej") --now "$t" --win "$BENCH_WINDOW_H"
}

# bottleneck_data <now>: the Bottlenecks rows as one JSON object, {rows, branches}. A row is {key, what,
# h, unit, detail} (a session row also carries `top`: its three biggest sessions as {target, h}); h is
# null when its source is unreadable. A pool's job-hours are the full queue waits of the jobs of completed
# runs created in the last 24h whatever the window, from the runner exporter's job records
# (github_job_queue_seconds_sum, the list fleet-bench throughput's quantiles come from). A run created
# earlier or still going is not in it, so it is not the wait inside a day, which is the sampled
# cc:pool_waiting gauge's job-hours: on 2026-12-12 the gauge read 6,979 personal job-hours (within 3% of
# GitHub's job records) and the archive 4,298, short an overnight backlog created before its window
# (ar-9454, ar-9470). Waits on GitHub's runners are pool github-hosted (POOL_HOSTED). Its detail counts those jobs and names the workflow whose jobs waited
# the most of those hours.
# A pool answer with no series ({}) is zero waited hours, not an unreadable
# source: the exporter lists only the jobs of completed runs created in the last 24h, so a restart or a pool idle that long
# leaves it empty (ar-9658). Only a failed query (Prometheus down or an error reply) leaves the rows null.
bottleneck_data() {
  local t="$1" pool jobs top
  pool=$(prom_map pool "sum by (pool) (label_replace($W (github_job_queue_seconds_sum), $POOL_HOSTED)) / 3600" "$t") || pool=null
  jobs=$(prom_map pool "sum by (pool) (label_replace($W (github_job_queue_seconds_count), $POOL_HOSTED))" "$t") || jobs=null
  top=$(pool_top "$t") || top=null
  bench_store bottleneck-json --pool <(printf '%s\n' "$pool") --jobs <(printf '%s\n' "$jobs") \
    --top <(printf '%s\n' "$top") \
    --stats <(window_stats "$t") \
    --runs <(bench_store runs-between --from $((t - BENCH_WINDOW_H * 3600)) --to "$t")
}

# bottleneck_section <now>: the hours lost in the window, biggest first, and the branches behind the
# failed runs, from bottleneck_data.
bottleneck_section() {
  local t="$1" win="${BENCH_WINDOW_H}h"
  echo "## Bottlenecks"
  echo
  echo "Hours lost over the last $win, from counts. The units differ, so the order says where to look first and the rows do not add up."
  echo
  bottleneck_data "$t" | bench_store bottleneck-table --data /dev/stdin
}

# bottleneck [--json] -- the Bottlenecks section, or the data behind it as JSON.
cmd_bottleneck() {
  case "${1:-}" in
    '') bottleneck_section "$(now)" ;;
    --json) bottleneck_data "$(now)" ;;
    *) say "usage: fleet-bench bottleneck [--json]"; return 2 ;;
  esac
}

# time_section <now>: where the window went per project and per plan, for reading against what the
# human said matters. There is no join yet from a hand-launched session to a row's priority.
time_section() {
  local t="$1" since=$((t - BENCH_WINDOW_H * 3600)) spend fig
  spend=$(spend_by_session "$t") || spend=null
  fig=$(fleet_cost_figure) || fig=null
  echo "## Where the time went"
  echo
  bench_store time-table --since "$since" --now "$t" --spend <(printf '%s\n' "$spend") --fig <(printf '%s\n' "$fig") \
    --merges <(bench_store merge-rows --until "$t" --since "$since") --stats <(window_stats "$t") --runs <(bench_store runs-between --from "$since" --to "$t")
}

# depth_section <now>: how each session spent itself, top spenders of tokens first. Whole sessions as
# of the last nightly, so a session the nightly has not seen is not listed.
depth_section() {
  echo "## Agent depth"
  echo
  echo "Whole sessions as of the last nightly, counted from the transcript's structure. A test run is one command, and a suite is many runs. Spent after the last edit is the share of tokens past its last commit or edit, so a high share on a long session is time spent waiting or polling."
  echo
  bench_store depth-table --rows <(session_rows "$1")
}

# session_time_section <now>: per project, where the hours of human sessions went, from `agent-panel
# time-use` by way of the nightly. Whole sessions: a long one counts all its hours the week it ends.
session_time_section() {
  echo "## Session time"
  echo
  echo "Whole sessions the nightly saw in the last $BENCH_TIME_DAYS days, hours by what was running, counted from the transcript's structure. Gate and test are commands named in ~/.config/agent-panel/time-use.conf; jobs is anything else running; parked is nothing running."
  echo
  bench_store session-time --rows <(outcomes_newest) --since $(( $1 - BENCH_TIME_DAYS * 86400 ))
}

ledger_section() {
  local counts="$1" over
  sed 's/^\(.*\)=\(.*\)$/- \1: \2/' <<<"$counts"
  if over=$(bench_store ledger-grown <(printf '%s\n' "$counts") 2>&1); then
    echo "- check: held"
  else
    echo "- check: ${over//$'\n'/; }"
  fi
}

wakes_lines() {
  local w win="${BENCH_WINDOW_H}h"
  # rc 1 from the op is a reply with no .all
  w=$($BENCH_WAKES_CMD --since "$win" --json 2>/dev/null) &&
    bench_store wakes --data <(printf '%s\n' "$w") --target "$WAKE_CALLS_TARGET" --win "$win" 2>/dev/null ||
    { echo "- calls per passing wake ($win): ? (\`agent-usage wakes\` unreadable)"; echo "- calls per wake, all ($win): ?"; return 0; }
}

# report_line <command> <label>: one scorecard row another tool writes (the nightly token-usage
# row, the newest stored week from day-log).
report_line() {
  local l
  l=$($1 2>/dev/null) && [ -n "$l" ] || l="$2: ? (\`$1\` unreadable)"
  echo "- $l"
}
