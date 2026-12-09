# shellcheck shell=bash
# fleet-bench lib/sample.sh: One sampler pass and the live ETA readers: the sample, eta, report and accuracy subcommands, new estimates and scores, and the fleet_bench.prom and fleet_projects.prom window publish.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# sample_rows -> the live session rows as progress lines (NIGHTLY, CHECKOUT and SHARED rows have no session)
# A row held open on the human's word (kept.jq, the shepherd's definition) is sampled held: true, so
# window_stats counts its STALLED minutes as HELD, not as the fleet's stall (ar-5151: the 11-23 Stalled
# row named dotfiles-agent-14, labelled manual by the human, at 23.7h). A row a failed source fed
# (fleet-sessions `blind`) is sampled blind: true and counted BLIND, not STALLED (ar-5878).
# Status 2 when the reader says the state document is stale or missing (its status 1, fleet_state_rows'
# contract: fleet-state's red to fix), 1 for any other failure: a reader that crashed or could not parse a
# fresh document, or a step of this sampler. jq's own statuses (2 parse, 5 runtime) are folded into 1.
sample_rows() {
  local t="$1" kept doc rc=0
  kept="$(grep -v '^#' "${BENCH_LIB_DIR:-$BENCH_BIN/../lib}/kept.jq")" || return 1
  doc=$($BENCH_SESSIONS_CMD "$STATE_FILE" "$t") || rc=$?
  case $rc in 0) ;; 1) return 2 ;; *) return 1 ;; esac
  # bounded: t is an epoch, the argjson lint asks; the rows come on stdin
  jq -c --argjson t "$t" "$JQ_LIB$kept"'
    select(type == "object" and (.session_id // "") != "" and (.bucket | IN("NIGHTLY", "CHECKOUT", "SHARED") | not))
    | {epoch: $t, at: ($t | iso), session_id, target, project, bucket,
       phases_done, phases_total, next_phase, finished: (.finished // false), idle_min, active_min,
       context_tokens, nudged, escalated, pr, plan_file, held: kept} + (if .blind == true then {blind: true} else {} end)' <<<"$doc" || return 1
}

# new_estimates <now> -> an estimate for every live, unfinished session with a phase count
# that has no estimate yet. Reads the whole progress history for the medians. The raw ETA is
# what gets scored; the calibration factor is the median raw ratio of that basis kind's past
# scores, kept in its own fields, so it never feeds back into the ratios it is made from.
new_estimates() {
  local t="$1" est="$ESTIMATES" sc="$SCORES"
  [ -s "$est" ] || est=/dev/null
  [ -s "$sc" ] || sc=/dev/null
  # bounded: a number, flag or timestamp; a numeric setting
  jq -cn --argjson t "$t" --argjson def "$BENCH_DEFAULT_PHASE_MIN" --argjson minb "$BENCH_BASIS_MIN_N" \
     "${CAL_ARGS[@]}" --slurpfile p <(progress_cat) --slurpfile e "$est" --slurpfile s "$sc" "$JQ_LIB"'
    ($p | group_by(.session_id) | map({key: .[0].session_id,
          value: (group_by(.plan_file) | map(phase_minutes) | add // [])}) | from_entries) as $bys
    | ($p | group_by(.project) | map({key: .[0].project,
          value: (group_by([.session_id, .plan_file]) | map(phase_minutes) | add // [])}) | from_entries) as $byp
    | ($e | map("\(.session_id)/\(.phases_done)/\(.phases_total)") | INDEX(.)) as $have
    | ($s | accuracy($minn; $lo; $hi) | INDEX(.basis)) as $acc
    | $p | map(select(.epoch == $t)) | .[]
    | select(.finished | not) | select(.phases_total != null and .phases_done != null)
    | select($have["\(.session_id)/\(.phases_done)/\(.phases_total)"] | not)
    | ($bys[.session_id] // []) as $s | ($byp[.project] // []) as $j
    | pace_pick($minb; $def; [["session-median", $s], ["project-median", $j]]) as $pp
    | ($t + (((.phases_total - .phases_done) * $pp.m * 60) | floor)) as $eta
    | ($acc[$pp.basis | kind].factor // null) as $f
    | {made_epoch: $t, made_at: ($t | iso), session_id, target, project, phases_done,
       phases_total, per_phase_min: ($pp.m | floor), eta_epoch: $eta, eta: ($eta | iso),
       basis: $pp.basis}
      + (if $f == null then {} else
           ($t + (($eta - $t) * $f | floor)) as $cal
           | {factor: $f, factor_n: $acc[$pp.basis | kind].n_ratio, cal_eta_epoch: $cal, cal_eta: ($cal | iso)} end)'
}

# new_scores -> a score for every estimate whose session has since finished. The finish is
# the first sample that read finished; when that was the session's first sample at all, the
# real finish was earlier and done_bound says "upper".
new_scores() {
  local sc="$SCORES"
  [ -s "$sc" ] || sc=/dev/null
  [ -s "$ESTIMATES" ] || return 0
  jq -cn --slurpfile p <(progress_cat) --slurpfile e "$ESTIMATES" --slurpfile s "$sc" '
    ($p | group_by(.session_id) | map(sort_by(.epoch)
          | {key: .[0].session_id,
             value: {first: .[0].epoch,
                     done: (map(select(.finished)) | .[0].epoch // null)}})
        | from_entries) as $f
    | ($s | map("\(.session_id)/\(.made_epoch)") | INDEX(.)) as $have
    | $e[] | . as $x | ($f[.session_id] // null) as $d
    | select($d != null and $d.done != null and $d.done > .made_epoch)
    | select($have["\(.session_id)/\(.made_epoch)"] | not)
    | {session_id, target, project, basis, made_epoch, eta_epoch, done_epoch: $d.done,
       done_bound: (if $d.done == $d.first then "upper" else "sampled" end),
       horizon_min: ((.eta_epoch - .made_epoch) / 60 | floor),
       error_min: (($d.done - .eta_epoch) / 60 | floor),
       ratio: (if .eta_epoch > .made_epoch
               then (($d.done - .made_epoch) / (.eta_epoch - .made_epoch) * 100 | floor) / 100
               else null end)}
      + (if .cal_eta_epoch == null then {} else
           {factor, cal_eta_epoch, cal_error_min: (($d.done - .cal_eta_epoch) / 60 | floor),
            cal_ratio: (if .cal_eta_epoch > .made_epoch
                        then (($d.done - .made_epoch) / (.cal_eta_epoch - .made_epoch) * 100 | floor) / 100
                        else null end)} end)'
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
    case $rows_rc in
      0) report_outcome NOOP "no live session" ;;
      2) report_outcome BLOCKED "the session rows are unreadable: $why" ;;
      *) report_outcome FAILED "the session rows step failed: $why"; return 1 ;;
    esac
    return 0
  fi
  progress_append "$rows"
  est=$(new_estimates "$t") || { report_outcome FAILED "estimate step failed"; return 1; }
  [ -n "$est" ] && printf '%s\n' "$est" >> "$ESTIMATES"
  sc=$(new_scores) || { report_outcome FAILED "score step failed"; return 1; }
  [ -n "$sc" ] && printf '%s\n' "$sc" >> "$SCORES"
  local fs
  fs=$(new_forecast_scores "$t") || { report_outcome FAILED "forecast score step failed"; return 1; }
  [ -n "$fs" ] && printf '%s\n' "$fs" >> "$FORECAST_SCORES"
  local n e s
  n=$(grep -c . <<<"$rows"); e=$(grep -c . <<<"$est"); s=$(grep -c . <<<"$sc")
  say "$n sessions, $e new estimates, $s new scores"
  publish_window "$t"
  findings_run "$t"
  epics_step "$t"
  fleet_cost_step
  report_outcome WORKED "$n sessions, $e estimates, $s scores"
}

# state_file_step <file> <every min> <timeout s> <name> <cmd...>: run cmd at most every <every> minutes
# and keep its JSON (it must have .total) as <file>. A failed run keeps the last file and waits the
# same interval (touch), so a reader's outage (Prometheus, gh, a bill's API) costs one attempt per
# interval; its as_of_epoch then reads stale on the Costs tab and in the KPI.
state_file_step() {
  local file=$1 every=$2 limit=$3 name=$4
  shift 4
  [ -z "$(find "$file" -mmin "-$every" 2>/dev/null)" ] || return 0
  mkdir -p "$(dirname "$file")"
  local tmp="$file.$$.tmp"
  if timeout "$limit" "$@" > "$tmp" 2>/dev/null && jq -e .total "$tmp" >/dev/null 2>&1; then
    mv "$tmp" "$file"
  else
    rm -f "$tmp"
    touch -c "$file"
    say "$name: the run failed; the last file stays"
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
  epics_sample "$1" || say "epics: the step failed; nothing frozen or scored"
}

# latest_live -> the newest sample's rows joined with each session's newest estimate, and
# late_min when the ETA it shows is already behind that sample. The estimate is not redone:
# it is scored as it was made. phase_since_epoch is the first sample at the session's current
# phases_done: when its open phase started, as near as the sample cadence can say. phase_active_base is
# the session's active_min (fleet-sessions' work time) at the first sample in that phase that has one,
# which fleet-sessions' overdue_of subtracts so a phase ages by work, not wall clock.
latest_live() {
  # shellcheck disable=SC2016  # literal jq
  _live_join progress_cat '
    # keyed by tojson, not IN($live[]): a scan of every live session per row was 2s of the 160k rows (ar-1140)
    ($p | map(select(.epoch == $last) | {key: (.session_id | tojson), value: true}) | from_entries) as $live
    | ($p | map(select($live[.session_id | tojson])) | group_by(.session_id)
        | map({key: .[0].session_id, value: map({epoch, phases_done, active_min})}) | from_entries) as $hist
    | $p[] | select(.epoch == $last)
    | . as $r
    | ([$hist[$r.session_id][] | select(.phases_done != $r.phases_done) | .epoch] | max) as $moved
    | [$hist[$r.session_id][] | select($moved == null or .epoch > $moved)] as $phase
    | . + {phase_since_epoch: ($phase | map(.epoch) | min),
           phase_active_base: ($phase | map(select(.active_min != null)) | min_by(.epoch) | .active_min // null)}'
}

# live_now -> latest_live without the phase history (phase_since_epoch, phase_active_base): the newest
# sample alone (progress_newest), for a reader of where each session stands now (the forecast, requests)
live_now() {
  # shellcheck disable=SC2016  # literal jq
  _live_join progress_newest '$p[] | select(.epoch == $last)'
}

# _live_join <rows reader> <jq>: the frame of latest_live and live_now. The jq sees the reader's rows as $p,
# the newest sample's epoch as $last and each session's newest estimate as $eta, and yields that sample's rows,
# which each gain eta (none once finished) and late_min when the ETA it shows is already behind that sample.
_live_join() {
  has_progress || return 0
  local est="$ESTIMATES"
  [ -s "$est" ] || est=/dev/null
  jq -cn --slurpfile p <("$1") --slurpfile e "$est" "$JQ_LIB"'
    ($p | max_by(.epoch) | .epoch) as $last
    | ($e | group_by(.session_id) | map(max_by(.made_epoch) | {key: .session_id, value: .}) | from_entries) as $eta
    | '"$2"' | . + {eta: (if .finished then null else $eta[.session_id] end)}
    | . + {late_min: ((.eta | shown_eta) as $s | if $s != null and $s < $last then (($last - $s) / 60 | floor) else null end)}'
}

cmd_eta() {
  if [ "${1:-}" = --json ]; then
    latest_live | jq -c "$JQ_LIB"'{target, session_id, phases_done, phases_total, finished,
      eta: (.eta.cal_eta // .eta.eta // null), eta_epoch: (.eta | shown_eta),
      raw_eta_epoch: (.eta.eta_epoch // null), factor: (.eta.factor // null), late_min,
      phase_since_epoch, phase_active_base,
      phase_min: (if .eta == null then null
                  elif .eta.phases_total > .eta.phases_done then (.eta | phase_s | round) / 60 | floor
                  else .eta.per_phase_min end),
      basis: (.eta | basis_label)}'
    return
  fi
  latest_live | jq -r "$JQ_LIB"'[.target, "\(.phases_done // "-")/\(.phases_total // "-")",
      (if .finished then "finished" else eta_cell end), (.eta | basis_label // "-")] | @tsv' |
    awk -F'\t' '{ printf "%-42s %-6s %-10s %s\n", $1, $2, $3, $4 }'
}

cmd_report() {
  local last
  if ! has_progress; then echo "no samples yet: run fleet-bench sample"; return 0; fi
  last=$(jq -rs "$JQ_LIB"'max_by(.epoch) | .epoch | hm' <(progress_cat))
  echo "Live sessions (sampled $last; ETA from measured phase times, x the basis's measured ratio once it has $BENCH_CAL_MIN_N scores)"
  printf '%-42s %-6s %-8s %-10s %s\n' SESSION PHASE BUCKET ETA BASIS
  latest_live | jq -r "$JQ_LIB"'[.target, "\(.phases_done // "-")/\(.phases_total // "-")", .bucket,
      (if .finished then "finished" else eta_cell end), (.eta | basis_label // "-")] | @tsv' |
    awk -F'\t' '{ printf "%-42s %-6s %-8s %-10s %s\n", $1, $2, $3, $4, $5 }'
  echo
  echo "ETA accuracy (error = actual finish - predicted; ratio = actual/predicted duration)"
  if [ ! -s "$SCORES" ]; then
    echo "  nothing scored yet: an ETA is scored when its session finishes"
  else
    jq -rs "${CAL_ARGS[@]}" "$JQ_LIB"'
      def line($label; err; rat): if length == 0 then empty else
        "  \($label): \(length) scored, median error \(map(err) | median) min, median |error| \(map(err | fabs) | median) min, median ratio \(map(rat // empty) | median // "-")" end;
      def line($label): line($label; .error_min; .ratio);
      (accuracy($minn; $lo; $hi) | .[]
        | "  \(.basis): \(.n) scored, median error \(.median_error_min) min, median |error| \(.median_abs_error_min) min, median ratio \(.median_ratio // "-")"),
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
  jq -cs "${CAL_ARGS[@]}" "$JQ_LIB"'accuracy($minn; $lo; $hi) | .[]' "$SCORES"
}

# window_stats <now> [since] -> one JSON object per session seen since <since> (default: the
# window): phases ticked, minutes per bucket (each sample owns the gap to the next one,
# capped; a STALLED sample the human held open, held: true, is HELD, one a failed source fed,
# blind: true, BLIND, never stalled_min),
# nudges and escalations (a flag turning on), peak context, first and last sample.
window_stats() {
  local t="$1"
  # bounded: a number, flag or timestamp; arithmetic, one number
  jq -cn --argjson since "${2:-$(( t - BENCH_WINDOW_H * 3600 ))}" --argjson cap $(( BENCH_GAP_CAP_MIN * 60 )) \
     --slurpfile p <(progress_cat) '
    $p | map(select(.epoch >= $since)) | group_by(.session_id) | .[] | sort_by(.epoch) | . as $r
    | [range(0; length - 1) | {b: (if $r[.].bucket != "STALLED" then $r[.].bucket elif $r[.].held == true then "HELD"
           elif $r[.].blind == true then "BLIND" else "STALLED" end),
         m: (([($r[. + 1].epoch - $r[.].epoch), $cap] | min) / 60)}] as $gaps
    | ($gaps | group_by(.b) | map({key: .[0].b, value: (map(.m) | add | floor)}) | from_entries) as $minutes
    | {session_id: .[0].session_id, target: (last.target), project: (last.project),
     plan: (last.plan_file // "" | sub(".*/"; "") | sub("\\.md$"; "")),
     phase: "\(last.phases_done // "-")/\(last.phases_total // "-")",
     ticked: (group_by(.plan_file) | map((last.phases_done // 0) - (map(.phases_done // 0) | min)) | add),
     working_min: ($minutes.WORKING // 0), waiting_min: ($minutes.NEEDS // 0), stalled_min: ($minutes.STALLED // 0),
     minutes: $minutes,
     nudges: ([range(1; length) | select($r[.].nudged == true and $r[. - 1].nudged != true)] | length),
     escalations: ([range(1; length) | select($r[.].escalated == true and $r[. - 1].escalated != true)] | length),
     peak_context: (map(.context_tokens // 0) | max), first_epoch: (.[0].epoch), last_epoch: (last.epoch)}'
}

# bench_prom <now> -> the fleet_bench.prom lines: the scorecard's window per project, waiting and
# stalled hours summed over the project's sessions. The KPIs ride along so a reader never runs `kpi`.
bench_prom() {
  local t="$1" pl="$2" kpis
  kpis=$(kpi_now "$t") || kpis='{}'
  # bounded: a number, flag or timestamp
  jq -rn --arg win "$BENCH_WINDOW_H" --slurpfile pl <(printf '%s\n' "$pl") --slurpfile w <(window_stats "$t") --argjson k "$kpis" \
     --slurpfile or <(oldest_requested "$t") --slurpfile pd <(prio_defaults) --arg vitals "$BENCH_VITALS" "$JQ_LIB$PROM_JQ$VITALS_JQ"'
    def h: . / 60 * 100 | round / 100;
    gauge("agent_bench_waiting_hours"; "Hours sessions sat in NEEDS over the last \($win)h.";
        $w | group_by(.project)[] | [{project: .[0].project}, (map(.waiting_min) | add | h)]),
      gauge("agent_bench_stalled_hours"; "Hours sessions sat in STALLED over the last \($win)h.";
        $w | group_by(.project)[] | [{project: .[0].project}, (map(.stalled_min) | add | h)]),
      gauge("agent_bench_kpi"; "The KPIs `fleet-bench kpi` prints, by window.";
        $k | to_entries[] | .key as $n | .value as $v | ("7d", "28d") as $d | [{kpi: $n, window: $d}, $v[$d]]),
      gauge("agent_bench_kpi_limit"; "Each KPI'"'"'s threshold from kpi-thresholds.";
        $k | to_entries[] | [{kpi: .key}, .value.threshold]),
      gauge("agent_bench_kpi_past"; "1 when a KPI is past its threshold, as fleet-bench judged it.";
        $k | to_entries[] | select(.value.status != "-") | [{kpi: .key}, (if .value.status == "past" then 1 else 0 end)]),
      gauge("agent_bench_kpi_subject"; "The row behind a KPI that names one, as project:id; the value is always 1.";
        ($or[] | [{kpi: "requested_unstarted_h", subject: "\(.project):\(.id)"}, 1]),
        ($pd[] | ([.origins[] | select(.origin != "unrecorded")] | first) as $o | select($o != null) | [{kpi: "prio_default", subject: $o.origin}, 1])),
      gauge("agent_bench_vital"; "The front-page KPIs from BENCH_VITALS, by the question each answers; the value is its row. Read each one from agent_bench_kpi.";
        vitals($vitals) | to_entries[] | [{question: .value.question, kpi: .value.kpi}, .key]),
      gauge("agent_chain_wip"; "Items at each step (a stage-registry state) of the work chain now, from the state files, and at each stage that counts one: dispatch what could start.";
        ($pl[0].steps[] | [{step}, .wip]), ($pl[0].stages[]? | [{stage}, .wip])),
      gauge("agent_chain_age_ratio"; "Each step'"'"'s age p90 over its bound in kpi-thresholds; past 1 is a bottleneck.";
        $pl[0].steps[] | [{step}, .ratio]),
      gauge("agent_chain_score"; "Each step'"'"'s or stage'"'"'s measure over its bound (fleet-bench pipeline): a step'"'"'s age p90 or the minutes dispatch has been held; 1 or more is over.";
        ($pl[0].steps[] | [{step}, .score]), ($pl[0].stages[]? | [{stage}, .score])),
      gauge("agent_chain_moves"; "Items each step took in and let out over the last hour, from the record.";
        $pl[0].steps[] | {step} as $l | (["in", .in_1h], ["out", .out_1h]) | [$l + {dir: .[0]}, .[1]]),
      gauge("agent_chain_drift"; "Queue items the record and the queue folders place at different steps.";
        [{}, $pl[0].drift]),
      gauge("agent_chain_inbox_drift"; "Lines the record holds in the inbox step against the lines the outbox and every ## Inbox hold, apart.";
        [{}, $pl[0].inbox_drift])'
}

# projects_prom -> the fleet_projects.prom lines: each project's state and its open release window,
# from hub's cards (stages.md "Project state" and "Release windows"). Carried is a committed row
# still open, the card's `open`, which the cut counts as carried. A closed window has no series of
# its own: its say/do is the last sample of its version. An unstated card ("") has no state series.
projects_prom() {
  local cards
  cards=$(timeout "$BENCH_HUB_TIMEOUT_S" $BENCH_HUB_PROJECTS_CMD 2>/dev/null | jq -ce '.cards | arrays') || return 1
  jq -rn --slurpfile c <(printf '%s\n' "$cards") "$PROM_JQ"'
    gauge("agent_project_state"; "Each project'"'"'s state from hub_core::projects::state (stages.md, Project state); the value is always 1.";
      $c[0][] | select((.state // "") != "") | [{project: .name, state: .state}, 1]),
    gauge("agent_project_window_rows"; "Rows of each project'"'"'s open release window by kind: committed at open, delivered, carried (committed and still open), dropped, interrupted.";
      $c[0][] | select(.window != null) | .window as $w | {project: .name, version: $w.version} as $l
      | (["committed", $w.committed], ["delivered", $w.delivered], ["carried", $w.open], ["dropped", $w.dropped], ["interrupted", $w.interrupted])
      | [$l + {kind: .[0]}, .[1]]),
    gauge("agent_project_window_days_left"; "Days until the open window'"'"'s due day; negative once it has passed, no series when it has no due day.";
      $c[0][] | select(.window != null) | [{project: .name, version: .window.version}, .window.days_left])'
}

# after_merge_prom <now> -> the fleet_after_merge.prom lines: the hosts each after-merge apply item
# (agent-land's {role} step: a task with a Roles: line) owns, from its Command: line's --limit, or
# inventory_host="all" when it has none (an "all" item checks every host). An open item gives the epoch
# it was queued; one that closed ok in AFTER_MERGE_DAYS gives the epoch it finished. home-config's
# ConvergenceDrift skips a host's drift either owns (prometheus-rules-jobs.yaml): the gap between a
# role merge and its apply (hc-1724). The label is inventory_host, as the workstation scrape sets host.
after_merge_prom() {
  local since=$(($1 - AFTER_MERGE_DAYS * 86400)) items
  # the queue is thousands of items: filter them on stdin, never as an argument
  items=$(bench_read $BENCH_ALL_ITEMS_CMD --since "$(date -ud "@$since" +%F)" 2>/dev/null \
    | jq -cs 'map(select((.task // "") | test("(?m)^Roles: ")))') || return 1
  # bounded: a number, flag or timestamp
  jq -rn --slurpfile am <(printf '%s\n' "$items") --argjson since "$since" "$PROM_JQ"'
    def hosts: ((.task // "") | [splits("\n") | select(startswith("Command: "))][0] // "" | capture("--limit (?<h>[^ ]+)").h // "all") | split(",")[];
    gauge("agent_after_merge_open_since_seconds"; "Epoch an open after-merge apply item was queued, per host its --limit names (all: every host); the drift it will apply is not ConvergenceDrift.";
        $am[0][] | select(.state != "done" and .queued != null) | {project, item: .slug} as $l | (.queued | fromdateiso8601) as $v | hosts | [$l + {inventory_host: .}, $v]),
      gauge("agent_after_merge_applied_seconds"; "Epoch an after-merge apply item closed ok, per host its --limit names (all: every host); a dry run older than it read the host before the apply.";
        $am[0][] | select(.state == "done" and .status == "ok" and .finished != null) | (.finished | fromdateiso8601) as $v | select($v >= $since)
        | {project, item: .slug} as $l | hosts | [$l + {inventory_host: .}, $v])'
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
# own pipeline.json (fleet_put, the one write path a push uses, beside worker_state_push's state.json).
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

# publish_window <now>: one pipeline_json for the snapshot and the gauges, so the line and Grafana
# cannot disagree, then bench_prom where node_exporter reads it. The snapshot comes first: it does
# not depend on the session progress the gauges need, and neither does fleet_projects.prom, which
# is removed when hub cannot be read: its series go stale rather than flatlining on old numbers.
# fleet_after_merge.prom is removed too when the queue cannot be read, so ConvergenceDrift fires rather than
# trusting an old list of owned hosts.
publish_window() {
  local pl d
  if pl=$(pipeline_json "$1"); then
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
