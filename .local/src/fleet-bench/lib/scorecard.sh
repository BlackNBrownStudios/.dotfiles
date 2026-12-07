# shellcheck shell=bash
# fleet-bench lib/scorecard.sh: The daily scorecard and its own sections: the scorecard, headline, sessions, stats and bottleneck subcommands, with time, depth, session-time, ledger and wakes sections.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# in_window <file> <epoch field> <now> [since] -> the file's rows whose field falls since
# <since> (default: the window)
in_window() {
  [ -s "$1" ] || return 0
  # bounded: since is an epoch
  jq -c --arg f "$2" --argjson since "${4:-$(( $3 - BENCH_WINDOW_H * 3600 ))}" 'select(.[$f] >= $since)' "$1"
}

# ci_window <now> [since] -> the same rows, merged in the window
ci_window() { in_window "$CI" merged_epoch "$@" | jq -c "$JQ_LIB"'select(claimed)'; }

cmd_headline() {
  local t; t=$(now)
  has_progress || { echo "bench: no samples yet"; return 0; }
  jq -rn --arg win "$BENCH_WINDOW_H" --slurpfile w <(window_stats "$t") --slurpfile s <(in_window "$SCORES" done_epoch "$t") \
     --slurpfile c <(ci_window "$t") "$JQ_LIB"'
    def h: . / 60 * 10 | floor / 10;
    "bench \($win)h: \($w | length) sessions, \($w | map(.ticked) | add // 0) phases ticked, "
    + "\($w | map(.waiting_min) | add // 0 | h)h waiting on you, \($w | map(.stalled_min) | add // 0 | h)h stalled, "
    + (if ($s | length) == 0 then "no ETA finished yet"
       else "\($s | length) ETAs scored, median \($s | map(.ratio // empty) | median | round2)x of predicted"
         + ($s | map(.cal_ratio // empty) | if length == 0 then ""
            else " (\(length) calibrated, median \(median | round2)x)" end) end)
    + (if ($c | length) == 0 then ""
       else ", \($c | map(.ci_red) | add) failed CI runs before merge in \($c | length) merged PRs" end)'
}

# runs_between <from> <to> -> the run ledger's rows that ended in that time
runs_between() { awk -F'\t' -v a="$1" -v b="$2" '$1 > a && $1 <= b' "$BENCH_RUNS_TSV" 2>/dev/null; }

# prom_map <label> <promql> <epoch> -> {label value: number}; rc 1 when unreadable. A recorded
# series can only answer instant lookups, so a replay has no answer to these.
prom_map() {
  [ -z "${BENCH_PROM_TSV:-}" ] || return 1
  prom_q "$2" "$3" | jq -c --arg l "$1" '[.data.result[] | {key: (.metric[$l] // "-"), value: (.value[1] | tonumber)}] | from_entries'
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
    # bounded: a number (epoch seconds, count or limit), not a collection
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
  # Through a file: the outcomes of a few thousand sessions are over the kernel's 128 KB limit on one argument.
  jq -cn --slurpfile w <(window_stats "$t") --slurpfile outcomes <(outcomes_latest) --slurpfile spendf <(printf '%s\n' "$spend") \
     --slurpfile c <(ci_window "$t") "$JQ_LIB"'
    def h: . / 60 * 10 | floor / 10;
    ($c | group_by(.session_id) | map({key: .[0].session_id, value: (map(.ci_red) | add)}) | from_entries) as $red
    | $outcomes[0] as $o | $spendf[0] as $spend
    | $w | sort_by(-.working_min) | .[] | ($o[.session_id] // {}) as $x
    | {session_id, target, plan, phase, ticked, working_h: (.working_min | h), waiting_h: (.waiting_min | h),
       stalled_h: (.stalled_min | h), nudges, peak_k: (.peak_context / 1000 | floor),
       prs_merged: $x.prs_merged, ci_reds: $red[.session_id], reverts: $x.reverted_7d,
       cost_usd: (if $x.cost_usd then $x.cost_usd * 100 | floor / 100 else null end),
       cost_24h: ($spend[.session_id] // null | if . then round2 else . end),
       edits: $x.edits, activity: $x.activity, tool_errors: $x.tool_errors}'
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
  jq -cn --slurpfile w <(has_progress && window_stats "$(now)" "$since") \
     --slurpfile c <(ci_window 0 "$since") '
    ($w | map({key: .session_id, value: del(.working_min, .waiting_min, .stalled_min)}) | from_entries) as $ws
    | ($c | group_by(.session_id)
       | map({key: .[0].session_id,
              value: {prs: length, lines_added: (map(.additions // 0) | add), lines_deleted: (map(.deletions // 0) | add),
                      ci_runs: (map(.ci_runs // 0) | add), ci_reds: (map(.ci_red // 0) | add)}})
       | from_entries) as $ci
    | (($ws | keys) + ($ci | keys) | unique)[] as $k
    | {session_id: $k} + ($ws[$k] // {sampled: false}) + {merged: ($ci[$k] // null)}'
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
  par_go counts ledger_counts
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
    canary_lanes_section
    echo
    canary_matrix_section
    echo
    sizes_section "$t"
    echo
    sections_section "$t"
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
    cmd_rules | sed 's/^\([a-z_]*\)=/- \1: /; /^- /!s/^/- /'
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
  if f=$(BENCH_NOW=$t cmd_forecast 2>/dev/null); then
    sed 's/^    /  - /; t; s/^  /- /' <<<"$f"
  else
    echo "- ? the forecast could not be made (fleet-bench forecast)"
  fi
  [ -s "$FORECASTS" ] || return 0
  # bounded: a number (epoch seconds, count or limit), not a collection
  label=$(jq -rs --argjson t "$t" 'map(select(.made_epoch <= $t - 3600 and .made_epoch >= $t - 172800)) | last | .label // empty' "$FORECASTS")
  [ -n "$label" ] || return 0
  echo
  if b=$(BENCH_NOW=$t cmd_vs "$label" 2>/dev/null); then
    sed 's/^    /  - /; t; s/^  /- /' <<<"$b"
  else
    echo "- ? baseline $label could not be compared (fleet-bench vs $label)"
  fi
}

# windows_section: per project its release window, scored against the rows it committed at
# open (`notes projects --commit`, stages.md "Release windows"): the open window so far, and the
# last cut's line from its frozen note. A project with neither is left out.
windows_section() {
  local pj
  echo "## Release windows"
  echo
  echo "A window commits its open rows when it opens; a later add waits for the next window unless it comes in by the interrupt lane. Carried is a committed row still open, dropped one closed without shipping. Rules: stages.md, Release windows."
  echo
  if ! pj=$(bench_read $BENCH_PROJECTS_CMD 2>/dev/null | jq -ce 'arrays'); then
    echo "- ? the projects could not be read ($BENCH_PROJECTS_CMD)"
    return 0
  fi
  jq -r 'map(select(.window != null or .last_window != null)) as $ps
    | if ($ps | length) == 0 then "- no project has a window snapshot yet" else
      ($ps[] | "- \(.name)"
        + (if .window then " \(.window.version) open since \(.window.opened)\(if .window.due then ", due \(.window.due)" else "" end): committed \(.window.committed), delivered \(.window.delivered), open \(.window.open), dropped \(.window.dropped), interrupted \(.window.interrupted)" else "" end)
        + (if .last_window then "\(if .window then ";" else "" end) last cut \(.last_window.version): \(.last_window.line)" else "" end))
      end' <<<"$pj"
}

# epics_section <now>: per project how its epic ETAs ran (each scored against its newest frozen
# baseline), the epics scored in the window, and the open ones behind their baseline.
epics_section() {
  local t="$1" ej
  echo "## Epic ETAs"
  echo
  echo "An open epic's ETA is when its last leaf row should land, frozen when the epic is first seen and again on each scope change, then scored once every leaf has landed. Ratio is actual over predicted duration. Formulas: the fleet-bench skill."
  echo
  if ! ej=$(epics_json "$t" 2>/dev/null); then
    echo "- ? the epics could not be read (fleet-bench epics)"
    return 0
  fi
  # bounded: a number (epoch seconds, count or limit), not a collection
  jq -r --argjson t "$t" --argjson win "$BENCH_WINDOW_H" "$JQ_LIB"'
    (.projects | map(select(.accuracy.scored > 0 or ([.epics[] | select(.baseline != null)] | length) > 0))) as $ps
    | if ($ps | length) == 0 then "- no epic has a frozen ETA yet" else
      ($ps[] | "- \(.project): \(.accuracy.scored) scored"
        + (if .accuracy.scored > 0 then ", median ratio \(.accuracy.median_ratio // "-"), \(.accuracy.on_time) on time, \(.accuracy.within_slow) within the slow end" else "" end)
        + ", \([.epics[] | select(.track == "behind")] | length) open behind, \([.epics[] | select(.track == "on track")] | length) on track"),
      (.projects[] | .project as $p | .epics[] | select(.score != null and .score.landed_epoch >= $t - $win * 3600)
        | "  - \($p) \(.id) \(.title): landed \(.score.landed_epoch | hm), predicted \(.score.pred_p50 | hm), ratio \(.score.ratio // "-"), \(.score.verdict)"),
      (.projects[] | .project as $p | .epics[] | select(.track == "behind")
        | "  - \($p) \(.id) \(.title): behind, frozen \(.baseline.p50 | hm), now \(.eta.cal_p50 // .eta.p50 | hm)")
      end' <<<"$ej"
}

# bottleneck_data <now> [scope] [since]: the Bottlenecks rows as one JSON object, {rows, branches}, the one
# computation the report (bottleneck_section) and `bottleneck --check` both read. A row is {key, what,
# h, unit, detail} (a session row also carries `top`: its three biggest sessions as {target, h}); h is
# null when its source is unreadable. Waited hours come from the queue length sampled every 10
# minutes, and low-water hours from fleet-dispatch stats' under_low_water gauge, sampled the same way.
# `sessions` skips the Prometheus and run-ledger reads and returns only the two session rows; `pools`
# reads only the pool rows (no series is as unreadable as no answer: cc:pool_waiting has a row for every
# pool, so an empty read means the rule or Prometheus is gone, not that nothing waited). <since>, an epoch,
# starts the session rows there instead of at the window start (window_stats).
bottleneck_data() {
  local t="$1" scope="${2:-all}" since="${3:-}" win="${BENCH_WINDOW_H}h" pool=null low=null
  if [ "$scope" = all ] || [ "$scope" = pools ]; then
    pool=$(prom_map pool "sum_over_time(cc:pool_waiting[$win:10m]) / 6" "$t") || pool=null
    [ "$pool" != '{}' ] || pool=null
  fi
  if [ "$scope" = all ]; then
    low=$(prom_map topic "sum_over_time(max by (topic) (mqtt_under_low_water{topic=~\"agents_.+_summary_dispatch\"})[$win:10m]) / 6" "$t") || low=null
  fi
  # bounded: pool and low are one hours figure per pool or topic; scope is --arg
  jq -n --arg scope "$scope" --argjson pool "$pool" --argjson low "$low" --slurpfile w <([ "$scope" = pools ] && echo "{}" || window_stats "$t" "$since") \
      --rawfile r <([ "$scope" != all ] || runs_between $((t - BENCH_WINDOW_H * 3600)) "$t") "$JQ_LIB"'
    def hours($k): map(.[$k]) | add // 0 | . / 60;
    def top($k): map(select(.[$k] > 0)) | sort_by(-.[$k]) | .[:3] | map({target, h: (.[$k] / 60)});
    def bad: map(select(.res != "pass"));
    def sess($key; $what; $k): {key: $key, what: $what, h: ($w | hours($k)), unit: "session-hours", top: ($w | top($k))}
      | .detail = (.top | map("\(.target) \(.h | round1)h") | join(", "));
    ($r | run_rows) as $runs
    | ($runs | map(.s) | add // 0 | . / 3600) as $editor
    | ($runs | bad | map(.s) | add // 0 | . / 3600) as $lost
    | ($runs | bad | group_by(.branch) | map({branch: .[0].branch, not_passed: length, h: (map(.s) | add / 3600)}) | sort_by(-.h)) as $branches
    | [ (if $pool == null then {key: "pools", what: "Pool queues", h: null, unit: "job-hours", detail: "prometheus unreadable"}
         else $pool | to_entries[] | select(.value >= 0.1) | {key: "pool:\(.key)", what: "Pool queue: \(.key)", h: .value, unit: "job-hours", detail: "jobs waiting, sampled every 10 minutes"} end),
        (if $low == null then {key: "low-water", what: "Queue under low water", h: null, unit: "hours", detail: "prometheus unreadable"}
         else ([$low[]] | max // 0) as $h | select($h >= 0.1) | {key: "low-water", what: "Queue under low water", h: $h, unit: "hours", detail: "runnable under DISPATCH_LOW_WATER, sampled every 10 minutes"} end),
        (select($lost > 0) | {key: "runs", what: "Local runs not passed", h: $lost, unit: "editor-hours", detail: "of \($editor | round1)h on all local runs"}),
        sess("waiting"; "Sessions waiting on you"; "waiting_min"),
        sess("stalled"; "Sessions stalled"; "stalled_min") ]
    | map(select($scope == "all" or ($scope == "sessions" and (.key == "waiting" or .key == "stalled"))
                 or ($scope == "pools" and (.key | startswith("pool"))))) as $rows
    | {rows: $rows, branches: $branches}'
}

# bottleneck_section <now>: the hours lost in the window, biggest first, and the branches behind the
# failed runs, from bottleneck_data.
bottleneck_section() {
  local t="$1" win="${BENCH_WINDOW_H}h"
  echo "## Bottlenecks"
  echo
  echo "Hours lost over the last $win, from counts. The units differ, so the order says where to look first and the rows do not add up."
  echo
  bottleneck_data "$t" | jq -r "$JQ_LIB"'
    "| Bottleneck | Hours | Unit | Detail |", "|---|---|---|---|",
    (.rows | sort_by(-(.h // -1)) | .[] | "| \(.what) | \(.h // "?" | if type == "number" then round1 else . end) | \(.unit) | \(.detail) |"),
    (if (.branches | length) == 0 then empty else
      "", "Branches by editor-hours on runs not passed. A suite is one run per class, so the run count alone overstates a retry.", "",
      "| Branch | Runs not passed | Hours |", "|---|---|---|",
      (.branches[:5][] | "| \(.branch) | \(.not_passed) | \(.h | round1) |") end)'
}

# bottleneck_bound <name>: that bound in KPI_THRESHOLDS, nothing when it is unset or not a number.
bottleneck_bound() {
  local v
  v=$(kpi_lines | sed -n "s/^$1=//p" | tail -1)
  [[ "$v" =~ ^[0-9]+(\.[0-9]+)?$ ]] && printf '%s' "$v"
}

# bottleneck_check_stalled <now>: the Sessions stalled row against stalled_session_hours_max. One line
# naming the top three sessions and exit 1 past the bound; exit 2 when the sampler is stale (its newest
# sample older than two cadences, so a dead sampler cannot read as no stall) or the bound is unset. It
# counts from the later of the window start and the watch's fix watermark (FIX_SINCE): a stall a merged
# fix ended is counted up to the fix, never for the next 24h, and a stall after it still trips.
bottleneck_check_stalled() {
  local t="$1" max last out since span
  max=$(bottleneck_bound stalled_session_hours_max) || { say "bottleneck --check stalled: no stalled_session_hours_max in $KPI_THRESHOLDS"; return 2; }
  last=$(jq -s 'map(.epoch) | max // 0' <(progress_cat) 2>/dev/null) || last=0
  [ $((t - ${last:-0})) -le $((BENCH_GAP_CAP_MIN * 60)) ] || { say "bottleneck --check stalled: the newest session sample in $DIR is older than $BENCH_GAP_CAP_MIN minutes"; return 2; }
  since=$((t - BENCH_WINDOW_H * 3600)); span="over the last ${BENCH_WINDOW_H}h"
  if [ "$FIX_SINCE" -gt "$since" ]; then since=$FIX_SINCE; span="since the fix at $(date -d "@$since" '+%F %H:%M')"; fi
  # bounded: a number (epoch seconds, count or limit), not a collection
  out=$(bottleneck_data "$t" sessions "$since" | jq -r --argjson max "$max" --arg span "$span" "$JQ_LIB"'
    .rows[] | select(.key == "stalled") | select(.h > $max)
    | "\(.h * 100 | round / 100) session-hours stalled \($span), past \($max): \(.detail)"') || { say "bottleneck --check stalled: its source cannot be read"; return 2; }
  [ -z "$out" ] || { printf '%s\n' "$out"; return 1; }
}

# bottleneck_check_pools <now>: every pool's waited job-hours (cc:pool_waiting over the window) against
# the one bound pool_wait_hours_max. One line naming each pool past it, the longest first, and exit 1;
# exit 2 when the bound is unset or Prometheus gave no pool series. A pool under 0.1 job-hours has no row, so a
# bound under 0.1 would never trip for it.
bottleneck_check_pools() {
  local t="$1" max data out
  max=$(bottleneck_bound pool_wait_hours_max) || { say "bottleneck --check pools: no pool_wait_hours_max in $KPI_THRESHOLDS"; return 2; }
  data=$(bottleneck_data "$t" pools) || { say "bottleneck --check pools: its source cannot be read"; return 2; }
  jq -e 'all(.rows[]; .h != null)' <<<"$data" >/dev/null || { say "bottleneck --check pools: Prometheus gave no pool series"; return 2; }
  # bounded: a number (epoch seconds, count or limit), not a collection
  out=$(jq -r --argjson max "$max" "$JQ_LIB"'
    [.rows[] | select(.h > $max)] | sort_by(-.h)
    | if length == 0 then empty else
        "pool waits past \($max) job-hours over the last '"$BENCH_WINDOW_H"'h: \(map("\(.key | sub("^pool:"; "")) \(.h | round1)h") | join(", "))" end' <<<"$data")
  [ -z "$out" ] || { printf '%s\n' "$out"; return 1; }
}

# bottleneck_check [stalled|pools]: one check, or both with no name. The fleet-bottleneck watch runs stalled,
# the pool-wait watch pools: two routes, since pool capacity is the human's call (ar-5157). Prints each
# check's line; exits with the worst code (2 unreadable over 1 tripped over 0).
bottleneck_check() {
  local t c r rc=0 names
  case "${1:-}" in
    '') names="stalled pools" ;;
    stalled|pools) names="$1" ;;
    *) say "usage: fleet-bench bottleneck --check [stalled|pools]"; return 2 ;;
  esac
  t=$(now)
  for c in $names; do
    "bottleneck_check_$c" "$t"; r=$?
    if [ "$r" -gt "$rc" ]; then rc=$r; fi
  done
  return "$rc"
}

# bottleneck [--json | --check [stalled|pools]] -- the Bottlenecks section, the data behind it as JSON, or
# the checks (bottleneck_check).
cmd_bottleneck() {
  case "${1:-}" in
    '') bottleneck_section "$(now)" ;;
    --json) bottleneck_data "$(now)" ;;
    --check) bottleneck_check "${2:-}" ;;
    *) say "usage: fleet-bench bottleneck [--json | --check [stalled|pools]]"; return 2 ;;
  esac
}

# time_section <now>: where the window went per project and per plan, for reading against what the
# human said matters. There is no join yet from a hand-launched session to a row's priority.
time_section() {
  local t="$1" since=$((t - BENCH_WINDOW_H * 3600)) spend fig merges
  spend=$(spend_by_session "$t") || spend=null
  fig=$(fleet_cost_figure) || fig=null
  merges=$(merge_rows "$t" "$since")
  echo "## Where the time went"
  echo
  # bounded: since, t are epochs; fig is the three cost figures
  jq -rn --argjson since "$since" --argjson t "$t" --slurpfile spendf <(printf '%s\n' "$spend") --argjson fig "$fig" --rawfile m <(printf '%s\n' "$merges") \
      --slurpfile w <(window_stats "$t") --rawfile r <(runs_between "$since" "$t") "$JQ_LIB"'
    $spendf[0] as $spend | def hours($k): map(.[$k]) | add // 0 | . / 60 | round1;
    def cost: if $spend == null then "-" else "$\(map($spend[.session_id] // 0) | add // 0 | round2)" end;
    ($r | run_rows) as $runs
    | ($m | split("\n") | map(select(. != "") | split("\t"))) as $rows
    | [$rows[] | select(.[0] | startswith("!")) | .[0][1:]] as $unread
    | ($rows | map(select((.[0] | startswith("!") | not) and (.[1] | tonumber) > $since and (.[1] | tonumber) <= $t)) | group_by(.[0])
       | map({key: .[0][0], value: length}) | from_entries) as $merged
    | (if $fig == null then "Agent spend: the hub Costs figure is unreadable."
       else "Agent spend over 24h: about $\($fig.usd) (API cash $\($fig.cash), subscription burn $\($fig.burn)), the hub Costs figure"
         + (if $spend == null then "." else "; $\([$fig.usd - ($w | map($spend[.session_id] // 0) | add // 0), 0] | max | round) of it on sessions no sample saw, the gateway and helper calls." end) end),
      "",
      "| Project | Sessions | Working h | Waiting h | Stalled h | Spend | Editor h | Editor h not passed | Commits on main |",
      "|---|---|---|---|---|---|---|---|---|",
      ((($w | map(.project)) + ($runs | map(.repo)) + ($merged | keys) | unique | map(select(. != null))) as $ps
       | $ps[] | . as $p | ($w | map(select(.project == $p))) as $g | ($runs | map(select(.repo == $p))) as $e
       | "| \($p) | \($g | length) | \($g | hours("working_min")) | \($g | hours("waiting_min")) | \($g | hours("stalled_min")) | \($g | cost) | "
         + "\($e | map(.s) | add // 0 | . / 3600 | round1) | \($e | map(select(.res != "pass") | .s) | add // 0 | . / 3600 | round1) | "
         + "\(if ($unread | index($p)) then "?" else ($merged[$p] // 0) end) |"),
      "",
      "| Plan | Project | Sessions | Working h | Phases ticked | Spend |",
      "|---|---|---|---|---|---|",
      ($w | group_by(.plan) | map({plan: (.[0].plan | if . == "" then "(no plan)" else . end), project: .[0].project, n: length,
          work: hours("working_min"), ticked: (map(.ticked // 0) | add), cost: cost}) | sort_by(-.work) | .[:10][]
       | "| \(.plan) | \(.project) | \(.n) | \(.work) | \(.ticked) | \(.cost) |")'
}

# depth_section <now>: how each session spent itself, top spenders of tokens first. Whole sessions as
# of the last nightly, so a session the nightly has not seen is not listed.
depth_section() {
  echo "## Agent depth"
  echo
  echo "Whole sessions as of the last nightly, counted from the transcript's structure. A test run is one command, and a suite is many runs. Spent after the last edit is the share of tokens past its last commit or edit, so a high share on a long session is time spent waiting or polling."
  echo
  session_rows "$1" | jq -rs "$JQ_LIB"'
    map(select(.activity != null)) | sort_by(-(.activity.tokens // 0)) | .[:15]
    | if length == 0 then "_No session in this window has been through the nightly yet._"
      else ("| Session | Test runs | Test runs per PR | CI polls | Tool calls | Tool errors | API messages | Tokens (M) | Spent after last edit |",
            "|---|---|---|---|---|---|---|---|---|",
            (.[] | .activity as $a
             | "| \(.target) | \($a.test_runs) | \(if (.prs_merged // 0) > 0 then $a.test_runs / .prs_merged | round1 else "-" end) | \($a.ci_polls) | \($a.tool_calls) | "
               + "\(if $a.tool_calls > 0 then "\((.tool_errors // 0) * 100 / $a.tool_calls | round)%" else "-" end) | \($a.api_messages // "-") | \(($a.tokens // 0) / 1000000 | round1) | "
               + "\(if ($a.edit_calls // 0) > 0 and ($a.tokens // 0) > 0 and $a.tokens_after_last_edit != null then "\($a.tokens_after_last_edit * 100 / $a.tokens | round)%" else "-" end) |"))
      end'
}

# session_time_section <now>: per project, where the hours of human sessions went, from `agent-panel
# time-use` by way of the nightly. Whole sessions: a long one counts all its hours the week it ends.
session_time_section() {
  echo "## Session time"
  echo
  echo "Whole sessions the nightly saw in the last $BENCH_TIME_DAYS days, hours by what was running, counted from the transcript's structure. Gate and test are commands named in ~/.config/agent-panel/time-use.conf; jobs is anything else running; parked is nothing running."
  echo
  # bounded: since is an epoch
  outcomes_newest | jq -rs --argjson since $(( $1 - BENCH_TIME_DAYS * 86400 )) "$JQ_LIB"'
    def h($k): map(.time_use[$k]) | add / 60 | round1;
    map(select(.time_use != null and .runner != true and .project != "_runner" and .updated_epoch >= $since))
    | group_by(.project) | sort_by(-(map(.time_use | add) | add))
    | if length == 0 then "_No session has a time split from the nightly in this window yet._"
      else ("| Project | Sessions | Work h | Gate h | Test h | Other jobs h | You h | Parked h |",
            "|---|---|---|---|---|---|---|---|",
            (.[] | "| \(.[0].project) | \(length) | \(h("work_min")) | \(h("gate_min")) | \(h("test_min")) | \(h("jobs_min")) | \(h("human_min")) | \(h("parked_min")) |"))
      end'
}

ledger_section() {
  local counts="$1" over
  sed 's/^\(.*\)=\(.*\)$/- \1: \2/' <<<"$counts"
  if over=$(ledger_check "$counts" 2>&1); then
    echo "- check: held"
  else
    echo "- check: ${over//$'\n'/; }"
  fi
}

wakes_lines() {
  local w win="${BENCH_WINDOW_H}h"
  w=$($BENCH_WAKES_CMD --since "$win" --json 2>/dev/null) && jq -e .all <<<"$w" >/dev/null 2>&1 \
    || { echo "- calls per passing wake ($win): ? (\`agent-usage wakes\` unreadable)"; echo "- calls per wake, all ($win): ?"; return 0; }
  # bounded: a number (epoch seconds, count or limit), not a collection
  jq -r --argjson target "$WAKE_CALLS_TARGET" --arg win "$win" '
    (.rows | map(select(.trigger == "background-task" and .verdict == "pass")) | first) as $p
    | (if $p == null then "- calls per passing wake (\($win)): - (no passing background-task wake)"
       else "- calls per passing wake (\($win)): median \($p.median) over \($p.wakes) wakes, target \($target) or fewer: \(if $p.median > $target then "past" else "ok" end)" end),
      "- calls per wake, all (\($win)): " + (if .all.wakes == 0 then "-"
        else "median \(.all.median), p90 \(.all.p90) over \(.all.wakes) wakes" end)' <<<"$w"
}

# report_line <command> <label>: one scorecard row another tool writes (the nightly token-usage
# row, the newest stored week from day-log).
report_line() {
  local l
  l=$($1 2>/dev/null) && [ -n "$l" ] || l="$2: ? (\`$1\` unreadable)"
  echo "- $l"
}
