# shellcheck shell=bash
# fleet-bench lib/scorecard.sh: The daily scorecard and its own sections: the scorecard, headline, sessions and stats subcommands, with time, depth, session-time, ledger and wakes sections.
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
    bench_store bottleneck-section --now "$t"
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
# Rust or bash: Rust, `src/bench/`: the compute is there, and the gathering that stayed bash goes with the entry | carried by: ar-8112 (P38) | system: telemetry
