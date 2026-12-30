# shellcheck shell=bash
# fleet-bench lib/scorecard.sh: The daily scorecard and its own sections: the scorecard subcommand (headline, sessions and stats are native: fleet/src/bench/native/scorecard_run.rs), with time, depth, session-time, ledger and wakes sections.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# fleet_cost_figure -> {usd, cash, burn}: the hub Costs card's figures (whole dollars, the
# last 24h); rc 1 when hub-figure cannot read one.
fleet_cost_figure() {
  local u c b
  u=$($BENCH_HUB_FIGURE_CMD costs_headline 2>/dev/null) && c=$($BENCH_HUB_FIGURE_CMD costs_api_cash 2>/dev/null) &&
    b=$($BENCH_HUB_FIGURE_CMD costs_sub_burn 2>/dev/null) || return 1
  jq -cen --arg u "$u" --arg c "$c" --arg b "$b" '{usd: ($u | tonumber), cash: ($c | tonumber), burn: ($b | tonumber)}' 2>/dev/null
}

cmd_scorecard() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_scorecard "$@"; return; }
  local t day out kpis
  t=$(now); day=$(date -d "@$t" +%F)
  bench_store has-progress || { say "no samples yet"; return 1; }
  mkdir -p "$BENCH_SCORECARD_DIR" || return 1
  out="$BENCH_SCORECARD_DIR/$day.md"
  bench_store source-read --now "$t" --read-cache "$BENCH_READ_CACHE" >/dev/null   # counts, models and sources read it back from the read cache: one status probe, one VictoriaMetrics read
  kpis=$(bench_store kpi-now --now "$t" --read-cache "$BENCH_READ_CACHE" --counts-to "$BENCH_READ_CACHE/counts")
  {
    echo "# Fleet bench, $day"
    echo
    echo "$(BENCH_NOW=$t "$SPLIT_BIN/fleet-bench" headline)."
    echo
    echo "## Vitals"
    echo
    bench_store vitals --spec "$BENCH_VITALS" --form table <<<"$kpis"
    echo
    echo "## KPIs"
    echo
    echo "Human sessions by when session-outcomes last saw them; (now) is a count taken at this run. Thresholds: $KPI_THRESHOLDS. \`fleet-triage improve\` names one past it at a time; retro files none."
    echo
    bench_store kpi-table --days "$BENCH_QUEUE_DAYS" <<<"$kpis"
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
    bench_store scorecard-part --now "$t" --read-cache "$BENCH_READ_CACHE" queue
    echo
    windows_section
    echo
    bench_store models-section --now "$t" --read-cache "$BENCH_READ_CACHE"
    echo
    trainee_section "$t"
    echo
    bench_store scorecard-part --now "$t" --read-cache "$BENCH_READ_CACHE" sources
    echo
    bench_store scorecard-part --now "$t" --read-cache "$BENCH_READ_CACHE" sizes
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
    "$SPLIT_BIN/fleet-bench" report | sed -n '/^ETA accuracy/,/^$/p' | sed '1d;/^$/d;s/^  /- /'
    echo
    echo "## Consolidation ledger"
    echo
    echo "Runners and timers may only shrink, against ~/.config/agentctl/ledger-baseline; each direct headless launch has its row in ~/.config/agentctl/PIPELINES.md."
    echo
    ledger_section "$(cat "$BENCH_READ_CACHE/counts")"
    echo
    echo "## Rule numbers"
    echo
    echo "Each provisional rule's number, re-measured; a moved one gets a cleanup item (standards.md, the last rule)."
    echo
    bench_store rules | sed 's/^\([a-z_]*\)=/- \1: /; /^- /!s/^/- /'
  } > "$out.tmp" && mv "$out.tmp" "$out" && cp "$out" "$BENCH_SCORECARD_DIR/latest.md" || return 1
  echo "$out"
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

# time_section <now>: where the window went per project and per plan, for reading against what the
# human said matters. There is no join yet from a hand-launched session to a row's priority.
time_section() {
  local t="$1" since=$((t - BENCH_WINDOW_H * 3600)) fig
  fig=$(fleet_cost_figure) || fig=null
  echo "## Where the time went"
  echo
  bench_store time-table --since "$since" --now "$t" --spend <(bench_store spend --now "$t") --fig <(printf '%s\n' "$fig") \
    --merges <(bench_store merge-rows --until "$t" --since "$since") --stats <(bench_store window-stats --now "$t") --runs <(bench_store runs-between --from "$since" --to "$t")
}

# depth_section <now>: how each session spent itself, top spenders of tokens first. Whole sessions as
# of the last nightly, so a session the nightly has not seen is not listed.
depth_section() {
  echo "## Agent depth"
  echo
  echo "Whole sessions as of the last nightly, counted from the transcript's structure. A test run is one command, and a suite is many runs. Spent after the last edit is the share of tokens past its last commit or edit, so a high share on a long session is time spent waiting or polling."
  echo
  bench_store depth-table --rows <(BENCH_NOW=$1 "$SPLIT_BIN/fleet-bench" sessions --json)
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
