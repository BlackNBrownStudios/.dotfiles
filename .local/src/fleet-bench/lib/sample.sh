# shellcheck shell=bash
# fleet-bench lib/sample.sh: One sampler pass and the live ETA readers: the sample, eta, report and accuracy subcommands and the window publish. The estimates, scores, window, live join and the fleet_bench, fleet_projects and fleet_after_merge prom lines are `fleet-bench store` ops (src/fleet/src/bench/sample.rs, prom.rs); this file keeps the steps, the state files and the pushes.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# sample_rows -> the live session rows as progress lines (NIGHTLY, CHECKOUT and SHARED rows have no session)
# A row held open on the human's word (shepherd::kept, src/fleet/src/shepherd/rows.rs) is sampled held: true, so
# window_stats counts its STALLED minutes as HELD, not as the fleet's stall (ar-5151: the 11-23 Stalled
# row named dotfiles-agent-14, labelled manual by the human, at 23.7h). A row a failed source fed
# (fleet-sessions `blind`) is sampled blind: true and counted BLIND, not STALLED (ar-5878). A row the shepherd
# paged the human about after a failed takeover (`takeover_paged`) is sampled paged: true: it waits on the
# human, so the fleet-bottleneck watch's stall now (stalled_now_min) leaves it out (ar-8560). A STALLED row
# parked on an active hold (session_holds) is sampled held: true, hold: <resource>: it waits on the hold, not
# on itself (ar-9602).
# Status 2 when the reader says the state document is stale or missing (its status 1, `agent-core state rows`'
# contract: fleet-state's red to fix), 1 for any other failure: a reader that crashed or could not parse a
# fresh document, or a step of this sampler, the sample-rows op included (src/fleet/src/bench/sample.rs session_rows).
sample_rows() {
  local t="$1" state doc holds rc=0
  state=$("$BENCH_BIN/agent-core" state file) || return 1
  doc=$($BENCH_SESSIONS_CMD "$state" "$t") || rc=$?
  case $rc in 0) ;; 1) return 2 ;; *) return 1 ;; esac
  holds=$(session_holds "$doc") && [ -n "$holds" ] || holds={}
  bench_store sample-rows --t "$t" --holds "$holds" <<<"$doc" || return 1
}

# findings_run <now>: gather what the rules read (Prometheus now and a sample and two back, the merges, a day of progress) and
# hand it to one `store findings-run`, which evaluates, stamps and appends to findings.jsonl (src/fleet/src/bench/cli/findings_cmd.rs;
# the rules and their whys: src/bench/findings.rs). A source that cannot be read is null there, and the pass says so on stderr.
# Never fails the sample that calls it, and a pass that read no Prometheus or failed is not recorded, so the store reads as not current.
findings_run() {
  local t="$1" s0 s1 s2
  s0=$(bench_store prom-snapshot --now "$t" --match) && s1=$(bench_store prom-snapshot --now "$t" --back 1) && s2=$(bench_store prom-snapshot --now "$t" --back 2) \
    || s0='null' s1='null' s2='null'
  mkdir -p "$DIR"
  bench_store findings-run --now "$t" --dir "$DIR" --kpi "$KPI_THRESHOLDS" \
    --prom <(printf '%s\n' "$s0" "$s1" "$s2") --merges <(bench_store merge-rows --until "$t") --progress <(progress_cat $((t - 86400))) || :
}

# carry_runs <now> <rows> -> the rows, each stamped by `store run-carry` with the seconds its stall or wait
# had sat by then (stalled_run_s, waiting_run_s), carried from its session's newest row in the window, so
# window_stats reads a run that began before its window whole, not as about BENCH_WINDOW_H (ar-9480). A session
# unseen for the whole window starts its runs again.
carry_runs() {
  local since=$(( $1 - BENCH_WINDOW_H * 3600 ))
  bench_store run-carry --since "$since" --cap $(( BENCH_GAP_CAP_MIN * 60 )) --prev <(progress_cat "$since") --rows <(printf '%s\n' "$2")
}

# session_holds <state document> -> {session_id: resource}, one entry per STALLED session parked on an active hold:
# its own running item (.item.slug; an `also` item is not the work it stalls on) carries hold:<resource> in its queue tags (agent-queue requeue
# --hold's tag, or one a session sets on its running item while it waits out the hold: start strips the queued tag) and agent-hold check --no-caller --for the item's grant names
# says held, so the hold is in force and grants it none. Only STALLED rows are asked, so a pass with none reads
# no queue. A row, queue or check that cannot be read adds nothing: a failed read leaves the stall
# counted, never hides one. Why: on 2026-12-13 fleet-bottleneck tripped on a session waiting out the forgejo
# hold (the forge answered 403), which only the hold's end could move (ar-9602).
session_holds() {
  local pairs items sid slug res names rc out='{}'
  pairs=$(jq -r 'select(type == "object" and .bucket == "STALLED" and (.session_id // "") != "" and .item.is? == "own")
    | "\(.session_id)\t\(.item.slug)"' <<<"$1" 2>/dev/null) || { echo '{}'; return 0; }
  [ -n "$pairs" ] || { echo '{}'; return 0; }
  items=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) || { echo '{}'; return 0; }
  while IFS=$'\t' read -r sid slug; do
    for res in $(jq -r --arg s "$slug" 'select(.slug? == $s) | (.tags // "") | split(" ")[] | select(startswith("hold:")) | ltrimstr("hold:")' <<<"$items" 2>/dev/null); do
      names=$($BENCH_GRANT_NAMES_CMD "$slug" 2>/dev/null) && [ -n "$names" ] || names=$slug
      rc=0
      # names is the grant-names word list, split on purpose
      # shellcheck disable=SC2086
      $BENCH_HOLD_CHECK_CMD "$res" --no-caller --for $names >/dev/null 2>&1 || rc=$?
      [ "$rc" = 1 ] || continue
      out=$(jq -c --arg s "$sid" --arg r "$res" '.[$s] = $r' <<<"$out")
      break
    done
  done <<<"$pairs"
  printf '%s\n' "$out"
}

# new_estimates <now> -> an estimate for every live, unfinished session with a phase count
# that has no estimate yet. Reads the whole progress history for the medians. The raw ETA is
# what gets scored; the calibration factor is the median raw ratio of that basis kind's past
# scores, kept in its own fields, so it never feeds back into the ratios it is made from.
new_estimates() {
  bench_store new-estimates --now "$1" --default-min "$BENCH_DEFAULT_PHASE_MIN" --basis-min "$BENCH_BASIS_MIN_N" \
    "${CAL_FLAGS[@]}" \
    --progress <(progress_cat) --estimates "$ESTIMATES" --scores "$SCORES"
}

# new_scores -> a score for every estimate whose session has since finished. The finish is
# the first sample that read finished; when that was the session's first sample at all, the
# real finish was earlier and done_bound says "upper".
new_scores() {
  bench_store new-scores --progress <(progress_cat) --estimates "$ESTIMATES" --scores "$SCORES"
}

cmd_sample() {
  local t rows est sc rows_rc=0 why=
  mkdir -p "$DIR"
  exec 9>"$DIR/.lock"
  flock -n 9 || { say "another sample is running"; return 0; }
  t=$(now)
  # Unreadable rows write no progress line; the steps that need none still run. A stale or missing state
  # document (rc 2) is fleet-state's red, which its unit and the fleet-state-fresh watch report, so this
  # pass is BLOCKED naming the reader's reason and exits 0, as a fleet-dispatch pass is: failing here
  # filed a second red against agentctl@fleet-bench (ar-8349). A step of this sampler failing is FAILED.
  rows=$(sample_rows "$t" 2>"$DIR/sample.err") || rows_rc=$?
  if [ -s "$DIR/sample.err" ]; then
    why=$(awk 'NF { l = $0 } END { print l }' "$DIR/sample.err")
    cat "$DIR/sample.err" >&2
  fi
  rm -f "$DIR/sample.err"
  if [ "$rows_rc" != 0 ]; then
    rows=""; why=${why:-no reason given}
    say "the session rows are unreadable ($why); no progress line written"
  fi
  if [ -z "$rows" ]; then
    [ "$rows_rc" != 0 ] || say "no live session"
    publish_window "$t"
    findings_run "$t"
    epics_step "$t"
    fleet_cost_step
    "$SPLIT_BIN/fleet-bench" kept-step
    case $rows_rc in
      0) report_outcome NOOP "no live session" ;;
      2) report_outcome BLOCKED "the session rows are unreadable: $why" ;;
      *) report_outcome FAILED "the session rows step failed: $why"; return 1 ;;
    esac
    return 0
  fi
  rows=$(carry_runs "$t" "$rows") || { report_outcome FAILED "the run carry step failed; no progress line written"; return 1; }
  progress_append "$rows"
  est=$(new_estimates "$t") || { report_outcome FAILED "estimate step failed"; return 1; }
  [ -n "$est" ] && printf '%s\n' "$est" >> "$ESTIMATES"
  sc=$(new_scores) || { report_outcome FAILED "score step failed"; return 1; }
  [ -n "$sc" ] && printf '%s\n' "$sc" >> "$SCORES"
  local fs
  fs=$(bench_store new-forecast-scores --dir "$DIR" --now "$t" --horizon "$BENCH_FORECAST_HORIZON_H") || { report_outcome FAILED "forecast score step failed"; return 1; }
  [ -n "$fs" ] && printf '%s\n' "$fs" >> "$FORECAST_SCORES"
  local n e s
  n=$(grep -c . <<<"$rows"); e=$(grep -c . <<<"$est"); s=$(grep -c . <<<"$sc")
  say "$n sessions, $e new estimates, $s new scores"
  publish_window "$t"
  findings_run "$t"
  epics_step "$t"
  fleet_cost_step
  "$SPLIT_BIN/fleet-bench" kept-step
  report_outcome WORKED "$n sessions, $e estimates, $s scores"
}

# state_file_step <file> <every min> <timeout s> <name> <cmd...>: run cmd at most every <every> minutes
# and keep its JSON (it must have .total) as <file>. A failed run keeps the last file and waits the
# same interval (touch), so a reader's outage (Prometheus, gh, a bill's API) costs one attempt per
# interval; its as_of_epoch then reads stale on the Costs tab and in the KPI. Until a run succeeds,
# <file>.failed makes every sample say the failure, so triage never reads it as recovered (ar-9518).
state_file_step() {
  local file=$1 every=$2 limit=$3 name=$4
  shift 4
  local failed="$file.failed" said="$name: the run failed; the last file stays"
  if [ -n "$(find "$file" -mmin "-$every" 2>/dev/null)" ]; then
    [ ! -e "$failed" ] || say "$said"
    return 0
  fi
  mkdir -p "$(dirname "$file")"
  local tmp="$file.$$.tmp"
  if timeout "$limit" "$@" > "$tmp" 2>/dev/null && jq -e .total "$tmp" >/dev/null 2>&1; then
    mv "$tmp" "$file"
    rm -f "$failed"
  else
    rm -f "$tmp"
    touch -c "$file"
    : > "$failed"
    say "$said"
  fi
}

# fleet_cost_step: the whole fleet's list-price estimate over 24h.
fleet_cost_step() {
  # shellcheck disable=SC2086  # the command is words
  state_file_step "$BENCH_FLEET_COST_FILE" "$BENCH_FLEET_COST_EVERY_MIN" "$BENCH_FLEET_COST_TIMEOUT" fleet-cost $BENCH_FLEET_COST_CMD
}

# epics_step <now>: freeze the epic baselines and write the scores this sample owes. A failure is
# said and the sample goes on: the session ETAs do not wait on the roadmaps.
epics_step() {
  bench_store epics-sample --now "$1" --read-cache "${BENCH_READ_CACHE:-}" || say "epics: the step failed; nothing frozen or scored"
}

# latest_live -> the newest sample's rows joined with each session's newest estimate, and
# late_min when the ETA it shows is already behind that sample. The estimate is not redone:
# it is scored as it was made. phase_since_epoch is the first sample at the session's current
# phases_done: when its open phase started, as near as the sample cadence can say. phase_active_base is
# the session's active_min (fleet-sessions' work time) at the first sample in that phase that has one,
# which fleet-sessions' overdue rule (the fleet crate's src/sessions/tick.rs overdue) subtracts so a phase ages by work, not wall clock.
latest_live() {
  has_progress || return 0
  bench_store live --phases --progress <(progress_cat) --estimates "$ESTIMATES"
}

# live_now -> latest_live without the phase history (phase_since_epoch, phase_active_base): the newest
# sample alone (`store live-now`, src/bench/native/reads.rs), for a reader of where each session stands now (the forecast, requests)
live_now() { bench_store live-now; }

cmd_eta() {
  case "${1:-}" in
    --json) latest_live | bench_store eta --json ;;
    *) latest_live | bench_store eta ;;
  esac
}

cmd_report() {
  local last
  if ! has_progress; then echo "no samples yet: run fleet-bench sample"; return 0; fi
  last=$(jq -rs "$JQ_LIB"'max_by(.epoch) | .epoch | hm' <(progress_cat))
  echo "Live sessions (sampled $last; ETA from measured phase times, x the basis's measured ratio once it has $BENCH_CAL_MIN_N scores)"
  printf '%-42s %-6s %-8s %-10s %s\n' SESSION PHASE BUCKET ETA BASIS
  latest_live | bench_store eta --report
  echo
  echo "ETA accuracy (error = actual finish - predicted; ratio = actual/predicted duration)"
  if [ ! -s "$SCORES" ]; then
    echo "  nothing scored yet: an ETA is scored when its session finishes"
  else
    bench_store accuracy --scores "$SCORES" --text "${CAL_FLAGS[@]}"
    jq -rs "$JQ_LIB"'
      def line($label; err; rat): if length == 0 then empty else
        "  \($label): \(length) scored, median error \(map(err) | median) min, median |error| \(map(err | fabs) | median) min, median ratio \(map(rat // empty) | median // "-")" end;
      def line($label): line($label; .error_min; .ratio);
      (map(select(.cal_eta_epoch != null)) | group_by(.basis | kind) | .[]
        | line("\(.[0].basis | kind) calibrated"; .cal_error_min; .cal_ratio)),
      (map(select(.horizon_min < 120)) | line("horizon under 2h")),
      (map(select(.horizon_min >= 120 and .horizon_min < 480)) | line("horizon 2-8h")),
      (map(select(.horizon_min >= 480)) | line("horizon over 8h")),
      (map(select(.done_bound == "upper")) | if length > 0 then "  \(length) finished before their first sample, so their real error is smaller than shown" else empty end)
    ' "$SCORES"
  fi
  echo
  echo "Fleet forecast accuracy (ratio = actual over predicted time to the last session's finish)"
  if [ ! -s "$FORECAST_SCORES" ]; then
    echo "  nothing scored yet: a baseline is scored when its sessions are all done, or after ${BENCH_FORECAST_HORIZON_H}h"
  else
    jq -rs "$JQ_LIB"'
      "  \(length) baselines scored: median ratio \(map(.ratio_p50 // empty) | median // "-")x as calibrated, \(map(.ratio_slow // empty) | median // "-")x at the slow end; \(map(select(.within_slow)) | length) of \(length) done inside the slow end",
      (.[-3:][] | "  \(.label): \(.resolved_by), \(.ratio_p50 // "-")x\(if .bound == "lower" then " or more (\(.open) still open)" else "" end), error \(.error_min // "-") min, \(.in) phases came in at \(.in_per_h)/h against \(.in_per_h_frozen)/h frozen")' "$FORECAST_SCORES"
  fi
  echo
  local r st
  proof_lib || return 0
  for r in fleet-bench fleet-review briefing; do
    st="$(proof_state_dir)/$r/last-outcome"
    printf '%s last outcome: %s\n' "$r" "$(cat "$st" 2>/dev/null || echo 'none recorded (not run under agentctl yet)')"
  done
}

cmd_accuracy() {
  [ "${1:-}" = --json ] || { echo "usage: fleet-bench accuracy --json" >&2; return 2; }
  [ -s "$SCORES" ] || return 0
  bench_store accuracy --scores "$SCORES" "${CAL_FLAGS[@]}"
}

# window_stats <now> [since] -> one JSON object per session seen since <since> (default: the
# window): phases ticked, minutes per bucket (each sample owns the gap to the next one,
# capped; a STALLED sample the human held open, held: true, is HELD, one a failed source fed,
# blind: true, BLIND, never stalled_min), the unbroken stall and wait up to its newest sample (stalled_now_min,
# waiting_now_min: whole, from the carry on its first sample when it began before <since>, carry_runs),
# nudges and escalations (a flag turning on), peak context, first and last sample.
window_stats() {
  local since=${2:-$(( $1 - BENCH_WINDOW_H * 3600 ))}
  bench_store window-stats --since "$since" --cap $(( BENCH_GAP_CAP_MIN * 60 )) --progress <(progress_cat "$since")
}

# bench_prom <now> -> the fleet_bench.prom lines: the scorecard's window per project, waiting and
# stalled hours summed over the project's sessions. The KPIs ride along so a reader never runs `kpi`.
bench_prom() {
  local t="$1" kpis
  kpis=$(kpi_now "$t") || kpis='{}'
  bench_store bench-prom --window-h "$BENCH_WINDOW_H" --vitals "$BENCH_VITALS" --pipeline <(printf '%s\n' "$2") \
    --kpis <(printf '%s\n' "$kpis") --windows <(window_stats "$t") --requested <(bench_read $BENCH_BOARD_CMD 2>/dev/null | bench_store oldest-requested --now "$t" 2>/dev/null) --prio <(BENCH_READ_CACHE=${BENCH_READ_CACHE:-} "$SPLIT_BIN/fleet-bench" prio-defaults --json 2>/dev/null)
}

# projects_prom -> the fleet_projects.prom lines: each project's state and its open release window,
# from hub's cards (stages.md "Project state" and "Release windows"). Carried is a committed row
# still open, the card's `open`, which the cut counts as carried. A closed window has no series of
# its own: its say/do is the last sample of its version. An unstated card ("") has no state series.
projects_prom() {
  # shellcheck disable=SC2086  # the command is words
  timeout "$BENCH_HUB_TIMEOUT_S" $BENCH_HUB_PROJECTS_CMD 2>/dev/null | bench_store projects-prom
}

# after_merge_prom <now> -> the fleet_after_merge.prom lines: the hosts each after-merge apply item
# (agent-land's {role} step: a task with a Roles: line) owns, from its Command: line's --limit, or
# inventory_host="all" when it has none (an "all" item checks every host). An open item gives the epoch
# it was queued; one that closed ok in AFTER_MERGE_DAYS gives the epoch it finished. home-config's
# ConvergenceDrift skips a host's drift either owns (prometheus-rules-jobs.yaml): the gap between a
# role merge and its apply (hc-1724). The label is inventory_host, as the workstation scrape sets host.
after_merge_prom() {
  local since=$(($1 - AFTER_MERGE_DAYS * 86400))
  # the queue is thousands of items: they go on stdin, never as an argument
  # shellcheck disable=SC2086  # the command is words
  bench_read $BENCH_ALL_ITEMS_CMD --since "$(date -ud "@$since" +%F)" 2>/dev/null | bench_store after-merge-prom --since "$since"
}

# pipeline_snapshot <json>: the file the pipeline line reads, renamed into place so no reader
# sees half of it. A failed build or write leaves the last one, whose as_of shows its age.
pipeline_snapshot() {
  local dir=${PIPELINE_SNAPSHOT%/*} tmp
  mkdir -p "$dir" && tmp=$(mktemp "$dir/.pipeline.XXXXXX") || return 1
  if printf '%s\n' "$1" >"$tmp" && chmod 0644 "$tmp" && mv -f "$tmp" "$PIPELINE_SNAPSHOT"; then return 0; fi
  rm -f "$tmp"
  return 1
}

# pipeline_push: on the fleet lease holder, every peer on the roster gets the snapshot just written, as its
# own pipeline.json (fleet_put, the one write path a push uses, beside fleet-sessions' state.json).
# fleet-bench runs only on the holder, so without it each peer's Flow and Home read the copy from the last
# time it held the lease (ar-7718). Off the holder (a hand run) nothing leaves, and neither does a snapshot
# written anywhere but the default path every peer reads. A peer that does not answer keeps its last copy,
# whose as_of marks it stale; the tick names it and goes on.
pipeline_push() {
  local rel=agentctl/pipeline/pipeline.json h i failed=()
  "${FLEET_LEASE:-fleet-lease}" held >/dev/null 2>&1 || return 0
  [ "$PIPELINE_SNAPSHOT" = "${XDG_STATE_HOME:-$HOME/.local/state}/$rel" ] || return 0
  # shellcheck source=/dev/null
  declare -F fleet_put >/dev/null || . "${BENCH_LIB_DIR:-$BENCH_BIN/../lib}/fleet-hosts.sh" && declare -F fleet_put >/dev/null ||
    { say "pipeline: fleet-hosts.sh has no fleet_put; no peer got the snapshot"; return 0; }
  local -a hosts=() pids=()
  fleet_hosts >/dev/null
  mapfile -t hosts < <(fleet_peers 2>/dev/null)
  for h in "${hosts[@]}"; do
    [ -n "$h" ] || continue
    fleet_put "$h" "$rel" <"$PIPELINE_SNAPSHOT" >/dev/null 2>&1 &
    pids+=("$!:$h")
  done
  for i in "${pids[@]}"; do wait "${i%%:*}" || failed+=("${i#*:}"); done
  [ ${#failed[@]} -eq 0 ] || say "pipeline: ${failed[*]} did not take the snapshot; each keeps its last copy"
  return 0
}

# publish_window <now>: one pipeline-read for the snapshot and the gauges, so the line and Grafana
# cannot disagree, then bench_prom where node_exporter reads it. The snapshot comes first: it does
# not depend on the session progress the gauges need, and neither does fleet_projects.prom, which
# is removed when hub cannot be read: its series go stale rather than flatlining on old numbers.
# fleet_after_merge.prom is removed too when the queue cannot be read, so ConvergenceDrift fires rather than
# trusting an old list of owned hosts.
publish_window() {
  local pl d
  if pl=$(bench_store pipeline-read --now "$1" ${BENCH_READ_CACHE:+--read-cache "$BENCH_READ_CACHE"}); then
    if pipeline_snapshot "$pl"; then pipeline_push; else say "could not write $PIPELINE_SNAPSHOT"; fi
  else
    say "pipeline: the rollup failed; the last snapshot stays"
    pl='{"steps": []}'
  fi
  if ! prom_textfile fleet_projects.prom projects_prom; then
    d=$(prom_textfile_target) && rm -f "$d/fleet_projects.prom"
    say "hub projects unreadable; fleet_projects.prom removed"
  fi
  if ! prom_textfile fleet_after_merge.prom after_merge_prom "$1"; then
    d=$(prom_textfile_target) && rm -f "$d/fleet_after_merge.prom"
    say "queue unreadable; fleet_after_merge.prom removed"
  fi
  has_progress || return 0
  prom_textfile fleet_bench.prom bench_prom "$1" "$pl" || say "could not write fleet_bench.prom"
}
# Rust or bash: Rust, `src/bench/`: the compute is there, and the gathering that stayed bash goes with the entry | carried by: ar-8112 (P38) | system: telemetry
