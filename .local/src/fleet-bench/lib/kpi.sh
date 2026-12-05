# shellcheck shell=bash
# fleet-bench lib/kpi.sh: KPI values and their breakdowns: the kpi, queue, requests, inflow, board, churn, startup, effect, models, skills, landed, sources and sizes subcommands.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# comms_kpi -> the comms snapshot's KPI object, or {} when there is none or it is stale, so both
# KPIs show - rather than an old number
comms_kpi() { $BENCH_COMMS_CMD kpi --json 2>/dev/null | jq -ce 'objects' 2>/dev/null || echo '{}'; }

# judge_kpi -> judge-eval's KPI object, the same shape, or {} when it cannot score
judge_kpi() { $BENCH_JUDGE_CMD kpi --json 2>/dev/null | jq -ce 'objects' 2>/dev/null || echo '{}'; }

# owners_kpi -> {owner_debt, unowned} as `fact-owners count --json` prints them, or {} when it cannot count.
# Counted now, so kpi_json reads each as a now row (a number, not a 7d/28d pair). owner_debt is the known
# copies still to remove; unowned the owned files with no Owners row. Both are counted there, never here.
owners_kpi() { timeout 60 $BENCH_OWNERS_CMD count --json 2>/dev/null | jq -ce 'objects | with_entries(select(.value | numbers))' 2>/dev/null || echo '{}'; }

# ask_kpi <now> -> the ask KPIs, the same shape, or {} when agent-ask cannot be read.
# human_answered_per_day: the human's touches in the window, a day, on the asks that reach them one at a
# time: answered by the human, or answered in the asking session (answer_note "in session: ", closed_reason
# "replied in session", or no answered_by, an in-session capture from before the field existed), dated by
# answered_at, else closed_at. One at a time is what agent-ask cmd_batch leaves out of the daily Decisions
# batch: judge_level critical or unscored, an approval, or an audit (audit_of; plan lively-penguin P5, ar-4078; it replaced the
# count of answers outside the asking chat, Go78lB, 2026-11-10).
# ask_wait_p90_min: p90 minutes from post to answer or close over the asks posted in the window, a
# pending one counted to now, so an ask nobody answers raises it (this replaced asks_stale).
# A cancelled ask was withdrawn by its asker and waited on no one.
ask_kpi() {
  local asks
  asks=$($BENCH_ASKS_ALL_CMD 2>/dev/null) || { echo '{}'; return 0; }
  jq -nc --argjson t "$1" --rawfile a <(printf '%s' "$asks") "$JQ_LIB"'
    def p90: sort | if length == 0 then null else .[(length * 0.9 | ceil) - 1] end;   # nearest rank
    [$a | split("\n")[] | select(length > 0) | split("\t")
     | {status: .[3], by: (.[17] // ""), c: (.[11] // ""), a: (.[8] // ""), x: (.[13] // ""),
        chat: (((.[23] // "") | startswith("in session")) or ((.[14] // "") | test("replied in session"))),
        batched: (.[4] != "approval" and (.[32] // "") == "" and ((.[33] // "") | IN("self", "repo", "fleet")))}
     | select(.c != "")
     | .c |= epoch | .a |= epoch | .x |= epoch] as $r
    | def w($d): ($t - $d * 86400) as $s
        | {human_answered_per_day: ([$r[] | select((.batched | not) and (.status == "answered" or .chat) and IN(.by; "human", ""))
                                     | (.a // .x) | select(. != null and . > $s and . <= $t)] | length / $d | round1),
           ask_wait_p90_min: ([$r[] | select(.status != "cancelled" and .c > $s and .c <= $t)
                               | (([.a // .x // $t, $t] | min) - .c) / 60] | p90 | if . == null then null else round end)};
    w(7) as $x | w(28) as $y | $x | keys_unsorted | map({(.): {"7d": $x[.], "28d": $y[.]}}) | add'
}

# startup_rows -> every SessionStart row, oldest first; jq's starts keeps the process starts
startup_rows() {
  [ -s "$CLAUDE_STARTUP_LOG" ] || return 0
  jq -c 'objects' "$CLAUDE_STARTUP_LOG" 2>/dev/null || true
}

# startup_kpi <now> -> the startup KPI object, the same shape as comms_kpi: the median ms from a
# process start to the turn-1 context over the starts in the window, all sessions (a headless start
# is as slow as a human one)
startup_kpi() {
  jq -nc --argjson t "$1" --slurpfile r <(startup_rows) "$JQ_LIB$STARTUP_JQ"'
    def w($d): [$r | starts[] | select(.epoch > $t - $d * 86400 and .epoch <= $t) | .ready_ms] | median;
    {startup_ready_ms_p50: {"7d": w(7), "28d": w(28)}}'
}

# sandbox_kpi <now> -> the lane sandbox KPI object, the same shape as comms_kpi. sandboxed_lane_pct: of
# the named lanes that ran claude or codex in the window (calls.jsonl, agent-run lib/calls.sh), the
# percent whose newest call ran under a lane sandbox profile (the record's sandbox field). A refused
# run makes no call (lib/sandbox.sh records it elsewhere). A raw-harness call has no shell to confine.
sandbox_kpi() {
  [ -s "$BENCH_CALLS" ] || { echo '{}'; return 0; }
  jq -nc --argjson t "$1" "$JQ_LIB"'
    [inputs | objects | select((.agent // "") != "" and (.harness == "claude" or .harness == "codex") and (.at | type) == "string")
     | {agent, sb: ((.sandbox // "") != ""), e: (.at | epoch)} | select(.e)] as $c
    | def w($d): [$c[] | select(.e > $t - $d * 86400 and .e <= $t)] | group_by(.agent) | map(max_by(.e).sb)
        | if length == 0 then null else (map(select(.)) | length) * 100 / length | round1 end;
    {sandboxed_lane_pct: {"7d": w(7), "28d": w(28)}}' "$BENCH_CALLS" 2>/dev/null || echo '{}'
}

# pool_kpi <now> -> the pool KPI object, the same shape as comms_kpi. pool_busy_share: the time average
# of cc:pool_busy over cc:pool_slots, summed over the pools fleet-dispatch's idle-pool rank term watches
# (BENCH_CLASSES `idle_pool.pools`), sampled every 10m, the measure of that term (plan
# can-we-wget-more-linked-pony P5; unity 0.592 over the 3 days before it went live, 2026-11-21). Read
# from VictoriaMetrics (vm_map): Prometheus keeps about 52 h, so both windows read from it were the same
# 2-day number. No knob, or VictoriaMetrics unread (a replay has no range answer), is no value.
pool_kpi() {
  local re q w7 w28
  re=$(prom_label_re "$(jq -c '.idle_pool.pools' "$BENCH_CLASSES" 2>/dev/null)")
  [ -n "$re" ] || { echo '{}'; return 0; }
  q="(sum(cc:pool_busy{pool=~\"$re\"}) / sum(cc:pool_slots{pool=~\"$re\"}))"
  w7=$(vm_map - "avg_over_time(${q}[7d:10m])" "$1") && [ -n "$w7" ] || w7='{}'
  w28=$(vm_map - "avg_over_time(${q}[28d:10m])" "$1") && [ -n "$w28" ] || w28='{}'
  jq -nc --argjson a "$w7" --argjson b "$w28" '
    def v: .["-"] | if type == "number" and (isnan | not) and (isinfinite | not) then (. * 1000 | round) / 1000 else null end;
    {pool_busy_share: {"7d": ($a | v), "28d": ($b | v)}}' 2>/dev/null || echo '{}'
}

# kpi_canary -> the canary score rows file, or /dev/null when there are none
kpi_canary() { [ -s "$CANARY" ] && printf '%s' "$CANARY" || printf /dev/null; }

# kpi_tokens -> each nightly token-usage snapshot (agent-usage tokens snapshot is its one writer), cut
# to the token KPIs' inputs, one a line; nothing when there are none
kpi_tokens() {
  local f=("$BENCH_TOKENS_DIR"/[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9].json)
  [ -e "${f[0]}" ] || return 0
  jq -c '{date, merged_prs, compactions, hand_to_compact, context_split, reads, start_context_median, sessions: ([.by_kind[]?.sessions | numbers] | add),
           totals: (.totals // {} | {responses, context, cache_write, tool_chars, tool_calls})}' "${f[@]}" 2>/dev/null || true
}

# parity_kpi <now> -> one {parity_bad_gap_<run type>_<model>: {7d, 28d, n, bad_rate, claude_rate}} per pair of a run type
# other than the default profile (claude) over the models window (models_json's done non-canary items): its non-landing share, the done items
# that did not land (no PR, failed, a limit or other unrated end) over all of them, less claude's own share, so
# a check or doc item that opens no PR weighs the same on both sides. A pair with under parity_min_n (kpi-thresholds, 10)
# done items has a null gap, never a rate on a handful. `parity_bad_gap_max` bounds every one (ar-5362).
parity_kpi() {
  local min=10 rt; rt=$(run_type_jq) || { echo '{}'; return 0; }
  [ -r "$KPI_THRESHOLDS" ] && min=$(kpi_lines | sed -n 's/^parity_min_n=\([0-9][0-9]*\)$/\1/p' | tail -1)
  models_json "$1" "" 2>/dev/null | jq -c --argjson min "${min:-10}" "$rt"'
    def share($r): [$r[] | .done] | add as $d | if ($d // 0) == 0 then null else 1 - (([$r[] | .landed] | add) / $d) end;
    (.models | map(select(.run_type == run_type_default))) as $c | share($c) as $cr
    | .models | map(select(.run_type != run_type_default and .done > 0)) | map(
        {key: ("parity_bad_gap_" + ("\(.run_type)_\(.model)" | gsub("[^A-Za-z0-9]+"; "_") | ascii_downcase)),
         value: ((1 - .landed / .done) as $b
           | {n: .done, bad_rate: ($b * 1000 | round / 1000), claude_rate: (if $cr == null then null else $cr * 1000 | round / 1000 end),
              "7d": (if .done < $min or $cr == null then null else (($b - $cr) * 1000 | round / 1000) end), "28d": null})})
    | from_entries' 2>/dev/null || echo '{}'
}

# kpi_live <now> -> the comms, judge, ask, startup, sandbox, pool, churn, owners and parity KPIs as one object
kpi_live() { jq -sc 'add' <(comms_kpi) <(judge_kpi) <(ask_kpi "$1") <(startup_kpi "$1") <(sandbox_kpi "$1") <(pool_kpi "$1") <(churn_kpi "$1") <(owners_kpi) <(parity_kpi "$1"); }

# kpi_json <now> <ledger counts> [live] -> one object keyed by KPI, in table order. live is
# kpi_live's object, read now when not given. kpi --at gives {} and no counts, so the comms and the
# counted-now KPIs read null: nothing records them as of a past time. chain gives {}: it keeps only
# counted-now rows.
kpi_json() {
  local lim='{}' cm=${3:-}
  [ -r "$KPI_THRESHOLDS" ] && lim=$(kpi_lines | kv_json)
  [ -n "$cm" ] || cm=$(kpi_live "$1")
  jq -n --argjson t "$1" --slurpfile o <(outcomes_newest) --slurpfile c <(ci_claimed) --slurpfile k "$(kpi_canary)" --slurpfile tk <(kpi_tokens) \
     --argjson pit "$(kv_json <<<"$2")" --argjson lim "$lim" --arg nowkeys "$KPI_NOW" \
     --argjson cm "$cm" --arg commskeys "$KPI_COMMS $KPI_JUDGE $KPI_ASKS $KPI_STARTUP $KPI_SANDBOX $KPI_POOL $KPI_CHURN" --arg ownerkeys "$KPI_OWNERS" "$KPI_DEFS"'
    win($t; 7) as $w7 | win($t; 28) as $w28
    | [($w7 | keys_unsorted[] | {key: ., value: {"7d": $w7[.], "28d": $w28[.], now: false}}),
       ((($commskeys | split(" ")) + ([$cm, $lim | keys[] | select(startswith("runner_score_")) | sub("_(min|max)$"; "")] | unique)
         + ($cm | keys | map(select(startswith("parity_bad_gap_")))))[]
        | {key: ., value: ({"7d": ((($cm[.] // {})["7d"] | numbers) // null),
                           "28d": ((($cm[.] // {})["28d"] | numbers) // null), now: false}
                          + (($cm[.] // {}) | {n, bad_rate, claude_rate} | with_entries(select(.value != null))))}),
       ($ownerkeys | split(" ")[] | {key: ., value: {"7d": (($cm[.] | numbers) // null), "28d": null, now: true}}),
       ($nowkeys | split(" ")[] | {key: ., value: ({"7d": (($pit[.] | numbers) // null), "28d": null, now: true}
          + ((($pit[. + "_short_days"] | numbers) // null) as $d | if $d != null then {short_days: $d} else {} end))})]
    | map(.key as $k | (if ($k | startswith("parity_bad_gap_")) then "parity_bad_gap" else $k end) as $lk | .value |= (
        (($lim[$lk + "_max"] | numbers) // null) as $max | (($lim[$lk + "_min"] | numbers) // null) as $min
        | . + {threshold: ($max // $min),
               bound: (if $max != null then "max" elif $min != null then "min" else null end)}
        | . + {status: (if .threshold == null or .["7d"] == null then "-"
                        elif (.bound == "max" and .["7d"] > .threshold)
                          or (.bound == "min" and .["7d"] < .threshold) then "past"
                        else "ok" end)}))
    | from_entries'
}

# kpi_trend <now> <days> -> one object a day, oldest first: {date, <kpi>: its 7d value as of that
# day's end}. The outcome rows are the history, so a trend needs no store of its own.
kpi_trend() {
  local ch; ch=$(churn_rows) || ch=null
  jq -nc --argjson t "$1" --argjson n "$2" --argjson ch "$ch" --slurpfile o <(outcomes_newest) --slurpfile c <(ci_claimed) --slurpfile k "$(kpi_canary)" --slurpfile tk <(kpi_tokens) "$KPI_DEFS$CHURN_JQ"'
    range($n - 1; -1; -1) as $i | ($t - $i * 86400) as $at
    | {date: ($at | strflocaltime("%Y-%m-%d"))} + win($at; 7) + churn_kpis($ch; $at; 7)'
}

# kpi_table <kpi json> -> the markdown table kpi prints and the scorecard carries
kpi_table() {
  jq -r --argjson days "$BENCH_QUEUE_DAYS" '"| KPI | 7d | 28d | threshold | status |", "|---|---|---|---|---|",
    (to_entries[] | .value as $v
     | "| \(.key)\(if $v.now then " (now)" else "" end) | \($v["7d"] // "-")\(if $v.short_days != null and $v["7d"] != null then " (\($v.short_days)d of \($days))" else "" end) | \($v["28d"] // "-") | \(if $v.bound then "\($v.bound) \($v.threshold)" else "-" end) | \($v.status) |")' <<<"$1"
}

# vitals_json <kpi json> -> the BENCH_VITALS rows in their order, each with the question it answers. A key
# kpi_json does not carry stays as a row with no value: a dropped row reads as a healthy one.
vitals_json() {
  jq -c --arg v "$BENCH_VITALS" "$VITALS_JQ"'. as $k | [vitals($v)[] | {"7d": null, "28d": null, threshold: null, bound: null, status: "-", now: false} + ($k[.kpi] // {}) + .]' <<<"$1"
}

# vitals_table <kpi json> -> the front page: the scorecard's first table and `kpi --vitals`
vitals_table() {
  vitals_json "$1" | jq -r '"| Question | KPI | 7d | 28d | threshold | status |", "|---|---|---|---|---|---|",
    (.[] | "| \(.question) | \(.kpi)\(if .now then " (now)" else "" end) | \(.["7d"] // "-") | \(.["28d"] // "-") | \(if .bound then "\(.bound) \(.threshold)" else "-" end) | \(.status) |")'
}

# wakes_lines -> the calls-per-wake lines under the KPI table, from `agent-usage wakes` over the
# scorecard window. Each API call re-reads the session's whole context, so calls per wake is the cost.
# A background-task wake whose run passed has nothing left to decide: its target is WAKE_CALLS_TARGET.
# queue_stats <now>: agent-queue's own stats over the last BENCH_QUEUE_DAYS days, or a failure
# when it cannot be read. agent-queue owns the store and the formulas; this only reads them.
queue_stats() {
  local since
  since=$(date -d "@$(( $1 - BENCH_QUEUE_DAYS * 86400 ))" +%F)
  $BENCH_QUEUE_STATS_CMD --since "$since" 2>/dev/null | jq -ce 'select(.done and .by_project)' 2>/dev/null
}

# queue_line < stats: the window in one line (the briefing prints it as is)
queue_line() {
  jq -r --argjson days "$BENCH_QUEUE_DAYS" '
    def m($v): if $v == null then "-" elif $v >= 120 then "\($v / 60 | floor)h" else "\($v)m" end;
    ([.done[]] | add // 0) as $n
    | "queue \($days)d: \($n) done (\(.done.ok // 0) ok, \(.done.failed // 0) failed, \(.done.cancelled // 0) cancelled), "
      + "\([.by_project[].prs] | add // 0) with a PR, \($n / $days * 10 | round / 10)/day, "
      + "wait median \(m(.wait_minutes_median)) p90 \(m(.wait_minutes_p90)) (\(.started_at_once // 0) started at once), "
      + "to PR median \(m(.to_pr_minutes_median))"
      + (.sitting | if . == null then "" else "; sitting: \(.runnable) can start, oldest \(m(.oldest_runnable[0].minutes))" end)'
}

cmd_queue() {
  local s
  case "${1:-}" in ""|--json) ;; *) say "usage: fleet-bench queue [--json]"; return 2 ;; esac
  s=$(queue_stats "$(now)") || { say "agent-queue stats unreadable"; return 1; }
  if [ "${1:-}" = --json ]; then printf '%s\n' "$s"; else queue_line <<<"$s"; fi
}

# cmd_requests [--json] [--since T]: the human's requests, from the queue, the fleet state document
# and the ETAs. T defaults to the last rundown, so a finished request is told once.
cmd_requests() {
  local json=0 since='' t items first done_items sessions='[]' etas last out
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --since) since=$(throughput_epoch "${2:-}") || return 2; shift 2 ;;
      *) say "usage: fleet-bench requests [--json] [--since T]"; return 2 ;;
    esac
  done
  t=$(now)
  if [ -z "$since" ]; then
    last=$(ls -t "$RUNDOWNS"/*.md 2>/dev/null | awk 'NR==1')
    if [ -n "$last" ]; then since=$(stat -c %Y "$last"); else since=$((t - BENCH_WINDOW_H * 3600)); fi
  fi
  items=$(bench_read $BENCH_ITEMS_CMD) || { say "the agent queue is unreadable"; return 1; }
  # Done items go back to the oldest live chain as well as to T: an earlier phase holds its report.
  first=$(jq -rs --argjson s "$since" '[$s] + [.[] | select(.priority == "urgent" and .after != null) | .queued | fromdateiso8601] | min' <<<"$items")
  done_items=$(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$first" +%F)") || { say "the agent queue's done items are unreadable"; return 1; }
  [ -r "$STATE_FILE" ] && sessions=$(jq -c '.sessions // []' "$STATE_FILE")
  etas=$(latest_live | jq -cs "$JQ_LIB"'map(select(.eta != null or .finished)
    | {key: .target, value: (if .finished then "finished" else eta_cell end)}) | from_entries')
  out=$(printf '%s\n%s\n' "$items" "$done_items" | jq -cs --argjson since "$since" \
    --slurpfile sessions <(printf '%s\n' "$sessions") --slurpfile etas <(printf '%s\n' "$etas") "$REQUESTS_JQ") || return 1
  if [ "$json" = 1 ]; then printf '%s\n' "$out"; else jq -r "$JQ_LIB$REQUESTS_TEXT_JQ" <<<"$out"; fi
}

# queue_section <now>: the queue line, what is active now, and the outcomes by project and by
# source (human, shepherd, board, ...), in the scorecard
queue_section() {
  local s
  echo "## Queue"
  echo
  s=$(queue_stats "$1") || { echo "- queue ${BENCH_QUEUE_DAYS}d: ? (\`agent-queue stats\` unreadable)"; return 0; }
  echo "Items agent-queue finished in the last ${BENCH_QUEUE_DAYS} days, from its own timestamps (\`agent-queue stats\`). Wait is queued to started; to PR is queued to finished, for items that recorded a PR."
  echo
  jq -r 'def l: to_entries | map("\(.key) \(.value)") | join(", ") | if . == "" then "none" else . end;
    "- active now: \(.active | l)", "- per day: \(.per_day | l)"' <<<"$s"
  queue_line <<<"$s" | sed 's/^/- /'
  local by
  for by in project source; do
    echo
    echo "| ${by^} | Done | OK | Failed | Cancelled | PRs | Wait median | To PR median |"
    echo "|---|---|---|---|---|---|---|---|"
    jq -r --arg k "by_$by" 'def m($v): if $v == null then "-" else "\($v)m" end;
      .[$k] | to_entries | sort_by(-.value.done, .key)[] | .key as $n | .value
      | "| \($n) | \(.done) | \(.ok) | \(.failed) | \(.cancelled) | \(.prs) | \(m(.wait_minutes_median)) | \(m(.to_pr_minutes_median)) |"' <<<"$s"
  done
}

# models_json <now> [by]: per model and run type (run_type: lib/run-types.sh run_type_jq, the run-type profile of the item's agent; the default when unset, unprofiled for a harness no profile takes), the queue items
# finished in the last BENCH_QUEUE_DAYS days (the model= fleet-dispatch stamped at start) joined to
# their sessions' outcomes (cost_usd, escaped PRs), and model-lane's runs in the same days by the model
# and run type of the harness they ran on (redo). Each item's verdict is the outcome agent-queue stamped on it at close
# (OUTCOME_JQ there: landed, no-pr, unrated, failed, cancelled); a cancel counts against no pairing.
# An item started before fleet-dispatch stamped model= takes the model its sessions spent most on
# (cost_by_model), or with no cost the one their rows name most (models), as the alias an item names
# (claude-opus-5-5 is opus); unrecorded is an item none of whose sessions has an outcomes row.
# An item's gateway_cost_usd beats its sessions' sum: one is metered dollars, the other a list-price
# estimate. A session counts once per row, however many items of a chain it ran. source says which
# a row's cost is, and mixed means it holds both. cost_per_pr divides by priced, the landed items with a known cost: a landed item with none would pass as free and pull
# the row under pairings that are fully priced. ci_prs are the landed items' PRs (prkeys) that
# have a pr-ci row: ci_red_per_pr is its red CI runs per PR, first_pass_share the
# share of those that ran a gate with no red gate run (the KPI of that name). points are the
# window points (source_attr) of the landed items' sessions, per pointed item: one with a known share.
# escaped is over the landed items of the last BENCH_ESCAPE_DAYS (escape_days), since a defect shows
# after the merge: those one of whose PRs a session-outcomes row reads reverted or fixed (a later fix
# that rewrote its lines and names it), over escaped_n, the ones one of whose PRs a final row (observed
# once its revert window had passed) read merged. Charged to the item's pairing, the model that wrote
# it, never to the sessions that reverted or fixed it. A landed item no final row read is in neither, so
# "not judged yet" never passes as "held". reverts and fixed split escaped by cause. A floor: a fix
# that names no PR, or a repo with no clone, is unseen, and a row reads fixes named after its first
# week only once session-outcomes re-reads it at SO_REWORK_VERIFY_DAYS. Rows are the pairings of the
# 7-day window; one with nothing in it shows no escapes.
# landed_rate is landed over landed_n, the items a harness could have landed (landed, no_pr, failed);
# an unrated item (a cause outside the model, a check or doc that opened no PR) is in done only, and a canary (the canary profile's item_match, run_mode_is) in canary alone. A run model-lane voided
# (voids.jsonl, `model-lane void`) is left out of runs, rated and redo; it still names its item's lane.
# by is a comma list of class, role and lane. role is the system a session outcome row carries (`system`:
# the `(area)` of the item's board row, fix(ci) -> ci, stamped by agentctl-session-outcomes), else the role
# model-lane logged on the item's run (`model-lane log --role`: a subagent's agent type, a runner's conf);
# _unscoped is an item with neither, never a role guessed from its title. With role, redo counts the
# runs of that role: a run of an item in the window takes the item's own role, so an item and its redo
# never split across two rows; a run of no item in the window takes the role it logged, else _unscoped.
# lane is the model-lane lane the item's run logged under (the
# run its lane_run= names; unrouted when it has none), so a lane's trial candidate is scored on its
# own lane's landings; with lane alone, redo counts the runs of that lane. This is the evidence a
# lane graduates or demotes on.
# lane_runs -> model-lane's run log, one row per run id, folded by lib/lane-runs.jq (the union merge of
# ~/.agent can leave a rewritten row beside its old copy). A line that is no JSON (a torn append) is skipped.
lane_runs() {
  local fold
  fold="$(grep -v '^#' "${BENCH_LIB_DIR:-$BENCH_BIN/../lib}/lane-runs.jq")" || return 1
  jq -cRn "$fold"'[inputs | fromjson? | objects | select(.id and .ts)] | lane_runs[]' "$BENCH_LANE_LOG" 2>/dev/null
}

models_json() {
  local since qday eday by="${2:-}" rt; since=$(( $1 - BENCH_QUEUE_DAYS * 86400 )) eday=$(date -d "@$(( $1 - BENCH_ESCAPE_DAYS * 86400 ))" +%F); qday=$(date -d "@$since" +%F); rt=$(run_type_jq) || return 1
  jq -cn --arg by "$by" --argjson days "$BENCH_QUEUE_DAYS" --argjson since "$since" --argjson edays "$BENCH_ESCAPE_DAYS" --argjson qday "$(date -d "$qday" +%s)" --argjson eday "$(date -d "$eday" +%s)" \
     --slurpfile items <(bench_read $BENCH_DONE_ITEMS_CMD --since "$([[ $qday < $eday ]] && echo "$qday" || echo "$eday")" 2>/dev/null) \
     --slurpfile outcomes <(outcomes_latest) \
     --slurpfile runs <(lane_runs) \
     --slurpfile voids <([ ! -s "$BENCH_LANE_VOIDS" ] || jq -cR 'fromjson? | select(.id)' "$BENCH_LANE_VOIDS" 2>/dev/null) \
     --slurpfile ci <([ ! -s "$CI" ] || jq -c 'select(.repo and .number)' "$CI" 2>/dev/null) \
     --slurpfile sa <(source_attr "$1" | jq -c '.sessions') "$JQ_LIB$rt"'
    def ratio($a; $b): if $b > 0 then ($a / $b * 100 | round / 100) else null end;
    ($by | split(",")) as $bys | ($bys | index("class") != null) as $cl | ($bys | index("lane") != null) as $ln | ($bys | index("role") != null) as $rl
    | ($runs | INDEX(.id)) as $rix | ($voids | INDEX(.id)) as $vix
    | ($ci | INDEX(itemkey)) as $cix | ($sa[0] // {}) as $sp |
    def metered: (.gateway_cost_usd // "") != "";
    def alias: capture("^claude-(?<f>[a-z]+)-").f // .;
    def canary: run_mode_is("canary");
    ($outcomes[0] // {}) as $o
    # own($h): the item sessions pair h (a run type) ran itself. A session of the default run type on an item of another
    # type is the reviewer or lander it handed off to, so its cost and points are Claude, never the pair.
    | def own($h): [sids[] | select(($o[.].harness // "") as $sh | ($sh != "" and run_type_of($sh) == run_type_default and $h != run_type_default) | not)];
      def cost_of($its; $h): ($its | map(select(metered) | .gateway_cost_usd | tonumber) | add // 0)
        + ($its | map(select(metered | not) | own($h)[]) | unique | map($o[.].cost_usd // 0) | add // 0);
      # the class a session outcome row carries, else the one model-lane logged for the run of the item (a trial on a harness
      # whose sessions record no class, codex among them, is still classed: lane_log stamps it on every pick)
      def cls: ([sids[] | $o[.].class // empty] | first) as $c
        | if $c then "\($c.kind // "untyped")/\($c.size // "-")" else ($rix[.lane_run // ""].class // "unclassed") end;
      def spent_most: [sids[] | $o[.] // empty] as $rows
        | ([$rows[] | .cost_by_model // {} | to_entries[] | select(.value > 0 and (.key | startswith("<") | not))]
            | group_by(.key) | map({key: .[0].key, usd: (map(.value) | add)}) | max_by(.usd) | .key)
          // ([$rows[] | .models // [] | .[] | select(startswith("<") | not)] | group_by(.) | max_by(length) | .[0]);
      ($items | map(. + {m: ((((.model | strings | select(length > 0)) // spent_most) | if . then alias else . end) // "unrecorded"), h: run_type,
               c: (if $cl then cls else null end), ro: (if $rl then item_role($o; $rix) else null end), l: (if $ln then $rix[.lane_run // ""].lane // "unrouted" else null end)})) as $every
    | ($every | map(select(finished_since($qday)))) as $all | ($every | map(select(finished_since($eday) and landed and (canary | not)))) as $elanded
    | ($all | map(select(.outcome != "cancelled"))) as $done
    | ($all | map(select(.outcome == "cancelled" and .end_reason == "returned"))) as $ret | ($every | map(select(.slug and .ro) | {key: .slug, value: .ro}) | from_entries) as $irole
    | ($runs | map(select(($vix[.id] | not) and (.ts | epoch) >= $since)
        | . + {h: run_type, ran: (.ran | if . then alias else . end), lane: (.lane // "unrouted"), r: ($irole[.item // ""] // .role // "_unscoped")})) as $rs
    # $firsts: the first rated run of each item on any pair (eval lane left out), so an item a trainee had
    # rejected is a miss for the trainee pair and no first success for the claude run that landed it.
    | ($rs | map(select(.outcome and .lane != "eval")) | group_by(.item // .id) | map(min_by(.ts))) as $firsts
    | ([($done + $ret)[] | {m, h, c, ro, l}] + (if $cl then [] else [$rs[] | {m: .ran, h, c: null, ro: (if $rl then .r else null end), l: (if $ln then .lane else null end)}] end) | unique_by([.m, .h, .c, .ro, .l])) as $pairs
    | {days: $days, escape_days: $edays, models: ($pairs | map(. as {m: $m, h: $h, c: $c, ro: $ro, l: $l}
        | ($done | map(select(.m == $m and .h == $h and .c == $c and .ro == $ro and .l == $l))) as $ia
        | ($ia | map(select(canary | not))) as $it
        | ($ia | map(select(canary)) | length) as $canaries
        | ($it | map(select(landed)) | length) as $landed
        | ($ia | map({landed: landed, canary: canary, source: (if metered then "gateway" elif any(own($h)[]; $o[.].cost_usd != null) then "list" else null end)})) as $priced_items
        | ($rs | map(select(($cl | not) and .ran == $m and .h == $h and (($rl | not) or .r == $ro) and (($ln | not) or .lane == $l)))) as $r
        | ($r | map(select(.outcome)) | length) as $rated
        | ($r | map(select(.outcome == "redo")) | length) as $redo
        | ($firsts | map(select(($cl | not) and .ran == $m and .h == $h and (($rl | not) or .r == $ro) and (($ln | not) or .lane == $l)))) as $first
        | ($first | map(select(.outcome == "ok")) | length) as $first_ok
        | cost_of($ia; $h) as $cost
        | ($priced_items | map(.source // empty) | unique) as $src
        | ($priced_items | map(select(.landed and .source and (.canary | not))) | length) as $priced
        | ($it | map(select(landed))) as $li
        | ($elanded | map(select(.m == $m and .h == $h and .c == $c and .ro == $ro and .l == $l) | escape($o) | select(.seen)) | escaped_cells) as $esc
        | [$li | map(prkeys[]) | unique[] | $cix[.] // empty] as $cr
        | ($li | map(own($h)[]) | unique | map($sp[.].points // empty)) as $pt
        | ($li | map(select(any(own($h)[]; $sp[.].points != null))) | length) as $pointed
        | ($ret | map(select(.m == $m and .h == $h and .c == $c and .ro == $ro and .l == $l and (canary | not))) | length) as $returned
        | ($it | map(select(.outcome == "no-pr")) | length) as $no_pr
        | ($it | map(select(.outcome == "failed")) | length) as $failed
        | ($landed + $no_pr + $failed) as $ln_n
        | ($cr | map(select(ran_gate))) as $ran | ($ran | map(select(first_try)) | length) as $fp
        | {model: $m, run_type: $h, harnesses: (run_type_harnesses[$h] // []), done: ($it | length), canary: $canaries, returned: $returned, landed: $landed, no_pr: $no_pr, landed_rate: ratio($landed; $ln_n), landed_n: $ln_n, landed_ci: wilson($landed; $ln_n),
           failed: $failed, unrated: ($it | map(select(.outcome == "unrated")) | length),
           fix_none: ($li | map(select(.review_fix == "none")) | length), fix_small: ($li | map(select(.review_fix == "small")) | length),
           runs: ($r | length), approved: ($r | map(select(.outcome == "ok")) | length), rated: $rated, redo: $redo, redo_rate: ratio($redo; $rated),
           first_attempt_ok: $first_ok, first_attempt_n: ($first | length), first_attempt_rate: ratio($first_ok; $first | length), first_attempt_ci: wilson($first_ok; $first | length),
           cost_usd: (if $h != run_type_default and ($src | length) == 0 then null else ($cost * 100 | round / 100) end), priced: $priced,
           cost_per_pr: (if $priced > 0 then (cost_of($it; $h) / $priced * 100 | round / 100) else null end),
           source: (if ($src | length) > 1 then "mixed" else ($src[0] // "-") end),
           ci_prs: ($cr | length), ci_red_per_pr: ratio($cr | map(.ci_red // 0) | add // 0; $cr | length),
           first_pass_share: ratio($fp; $ran | length), first_pass_n: ($ran | length), first_pass_ci: wilson($fp; $ran | length),
           points: (if $pointed > 0 then ($pt | add | round2) else null end),
           points_per_pr: (if $pointed > 0 then ($pt | add / $pointed | round2) else null end)}
          + $esc + (if $cl then {class: $c, runs: null, approved: null, rated: null, redo: null, redo_rate: null} else {} end)
          + (if $rl then {role: $ro} else {} end) + (if $ln then {lane: $l} else {} end)))}'
}

# models_section <now> [by]: the models table, in the scorecard; by (a comma list) splits each pairing
# by class, the task class stamped on its sessions' outcome rows (kind/size, from the item's roadmap
# row), by role, the system of that row, and by lane, the model-lane lane its run logged under
models_section() {
  local j by="${2:-}" cols="" lead=""
  echo "## Models"
  echo
  echo "Queue items finished in the last ${BENCH_QUEUE_DAYS} days by the model and run type they started on (the run-type profile of the item's harness, \`fleet-dispatch profiles\`; unprofiled is a harness no profile takes), joined to their sessions' outcomes; redo is model-lane's runs on that pairing that were put back in the queue (\`model-lane report\`), less the runs \`model-lane void\` voided. Each item is counted by the \`outcome\` agent-queue stamped at its close: Landed is done ok with a PR; No PR is done ok with no PR on a kind whose exit is a PR; Unrated is an item whose verdict says nothing of the model (a check or doc kind that opened no PR, an end outside the model); Rate is Landed over Landed, No PR and Failed; Returned are items sent back to their board row to wait on an ask, a hold or a gate (cancelled, \`end_reason: returned\`): a workflow wait, in no Done, Rate or Failed. Source says what a cost is: list is an estimate at list price, not money paid; gateway is dollars metered at the LiteLLM gateway; mixed holds both. Per PR counts only PRs with a known cost. CI red is red CI runs per landed PR with a \`pr-ci\` row, first pass the share of those green first time. Points are percent points of the pairing's sources' weekly windows its landed items' sessions used (\`fleet-bench sources\`), per PR with a known share. Counts, not a winner: pairings ran different tasks."
  echo
  j=$(models_json "$1" "$by") || { echo "- models: ? (queue, outcomes or run-type profiles unreadable)"; return 0; }
  case ",$by," in *,class,*)
    echo "Class is kind/size of the item's roadmap row, stamped on its sessions' outcome rows by \`agentctl-session-outcomes\`; unclassed is an item none of whose sessions carries one (a row written before the stamp, or no row). Redo is model-lane's and has no class, so it is left out."
    echo
    cols="Class | "; lead='\(.class) | ' ;;
  esac
  case ",$by," in *,role,*)
    echo "Role is the system the item's board row is scoped to (\`fix(ci)\` is ci), stamped on its sessions' outcome rows by \`agentctl-session-outcomes\`, else the role \`model-lane log --role\` recorded on its run (a subagent's agent type, a runner's conf); _unscoped is an item with neither. Redo counts the runs of that role: a run of an item in the window takes the item's role, any other the role it logged."
    echo
    cols="${cols}Role | "; lead="${lead}"'\(.role) | ' ;;
  esac
  case ",$by," in *,lane,*)
    echo "Lane is the model-lane lane the item's run logged under (the run its \`lane_run=\` names); unrouted is an item that started with none."
    echo
    cols="${cols}Lane | "; lead="${lead}"'\(.lane) | ' ;;
  esac
  echo "An item that ended for a cause outside the model (\`end_reason\` ${UNRATED_ENDS// /, }: a quota end, a provider failure, a kill) is Unrated: in Done, not in Rate or Failed. A canary item (\`from: canary\`) is an eval, not work: it is in the Canary column and in no other count of the row but Cost, so Done, Landed and Rate are real work only. First attempt is the share of items whose first rated run, on any pairing, was this one's and approved (a trainee diff the review rejected is a miss for its harness, and no first success for the Claude run that lands the row after); runs in lane eval are left out. Redo counts model-lane runs, not items, so a canary run outside lane eval still shows there. Cost and Points count only the sessions the pairing ran itself, never the Claude reviewer's or lander's, and Cost reads - when none of them has a price (agy publishes none)."
  echo
  echo "Rate and First pass show their Wilson 95% interval and n (rated items; PRs whose CI ran a gate), so a rate on a few items reads as the range it is; CI red is a mean count per PR, so it shows its n (PRs with a \`pr-ci\` row) and no interval."
  echo
  echo "Escaped per landed is the quality after merge, charged to the pairing that wrote the PR, over the landed items of the last ${BENCH_ESCAPE_DAYS} days: of those one of whose PRs a session-outcomes row read merged once its revert window had passed (n), the share with a PR later reverted, or rewritten by a fix that names it (session-outcomes' verified \`rework\`), with its Wilson 95% interval. It is a floor: a fix that names no PR, a revert pushed without a PR, or a repo with no clone is unseen, an item landed in the last week is not judged yet, and a fix named after the first week shows once session-outcomes re-reads the row at 30 days."
  echo
  local redo_h="Redo | " redo_c='\(.redo) | ' hdr
  case ",$by," in *,class,*) redo_h="" redo_c="" ;; esac
  hdr="${cols}Model | Run type | Done | Canary | Returned | Landed | No PR | Unrated | Rate | Failed | ${redo_h}First attempt | Escaped per landed | Cost | Per PR | Source | CI red | First pass | Points | Points per PR"
  echo "| $hdr |"
  echo "|$(sed 's/[^|][^|]*/---/g' <<<"$hdr")|"
  jq -r "$JQ_LIB"'def d: if . == null then "-" else tostring end;
    .models | sort_by(.class, .role, .lane, -.done)[]
    | "| '"$lead"'\(.model) | \(.run_type) | \(.done) | \(.canary) | \(.returned) | \(.landed) | \(.no_pr) | \(.unrated) | \(ci_cell(.landed_rate; .landed_ci; .landed_n)) | \(.failed) | '"$redo_c"'\(ci_cell(.first_attempt_rate; .first_attempt_ci; .first_attempt_n)) | \(ci_cell(.escaped_rate; .escaped_ci; .escaped_n)) | \(if .cost_usd == null then "-" else "$\(.cost_usd)" end) | \(if .cost_per_pr == null then "-" else "$\(.cost_per_pr)" end) | \(.source) | \(if .ci_red_per_pr == null then "-" else "\(.ci_red_per_pr) (n \(.ci_prs))" end) | \(ci_cell(.first_pass_share; .first_pass_ci; .first_pass_n)) | \(.points | d) | \(.points_per_pr | d) |"' <<<"$j"
}

# trainee_section <now>: the trainee ladder in the scorecard. Per pair (lane trainee in model-lane's log,
# the models table's own join): runs, approved (the batch review's ok), rejected (redo), landed (done ok
# with a PR, outcome landed). Then the pool and the floor as fleet-dispatch reads them (BENCH_TRAINEE_CMD).
trainee_section() {
  local j p
  echo "## Trainee"
  echo
  echo "Free-model pairs on easy rows, over the last ${BENCH_QUEUE_DAYS} days: runs logged under lane trainee (a promoted pair's direct runs log there too, with no review), approved and rejected by the batch review or the run's own outcome, landed is done ok with a PR, split by what the review changed first (the item's \`review_fix\`: none, small; a landing the review did not record counts in neither, and a rejected diff is the Rejected column). Pool is the open agent-board rows a trainee takes, with the commonest refusal; floor is whether dispatch starts trainee runs at the time this scorecard ran, and why not (\`fleet-dispatch trainee-pool\`). Promotion bars: \`model-lane score --dry\`."
  echo
  if p=$($BENCH_TRAINEE_CMD 2>/dev/null) && jq -e '.floor' <<<"$p" >/dev/null 2>&1; then
    jq -r '"- Pool: \(.eligible) of \(.rows) open agent-board rows" + (if (.refused | length) > 0 then ", most turned away: \(.refused[0].why) (\(.refused[0].count))" else "" end)
      + "\n- Floor now: \(.floor.state)" + (if .floor.why != "" then ", \(.floor.why)" else "" end)' <<<"$p"
  else
    echo "- Pool and floor: ? (fleet-dispatch trainee-pool unreadable)"
  fi
  j=$(models_json "$1" lane) || { echo "- Pairs: ? (queue, outcomes or run-type profiles unreadable)"; return 0; }
  echo
  if ! jq -e '.models | map(select(.lane == "trainee")) | length > 0' <<<"$j" >/dev/null; then
    echo "- Pairs: no trainee runs in the window"; return 0
  fi
  echo "| Pair | Runs | Approved | Rejected | Landed | Landed as is | Landed with a small fix |"
  echo "|---|---|---|---|---|---|---|"
  jq -r '.models | map(select(.lane == "trainee")) | sort_by(-.runs, .run_type, .model)[]
    | "| \(.run_type):\(.model) | \(.runs) | \(.approved) | \(.redo) | \(.landed) | \(.fix_none) | \(.fix_small) |"' <<<"$j"
}

# by_dims LIST: a --by comma list of class, role and lane in any order, each at most once, as the one
# order the table's columns take (class,role,lane); rc 1 on an empty list, an unknown word or a repeat.
by_dims() {
  local d out="" w ws
  IFS=, read -ra ws <<<"$1"
  [ -n "${ws[*]}" ] || return 1
  for w in "${ws[@]}"; do case "$w" in class | role | lane) ;; *) return 1 ;; esac; done
  [ -z "$(printf '%s\n' "${ws[@]}" | sort | uniq -d)" ] || return 1
  for d in class role lane; do case ",$1," in *,"$d",*) out="${out:+$out,}$d" ;; esac; done
  printf '%s\n' "$out"
}

cmd_models() {
  local j by="" json=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --by) by=$(by_dims "${2:-}") || { say "models: --by takes class, role, lane or a comma list of them, each once"; return 2; }
            shift 2 ;;
      *) say "usage: fleet-bench models [--by class,role,lane] [--json]"; return 2 ;;
    esac
  done
  j=$(models_json "$(now)" "$by") || { say "the queue, the outcomes or the run-type profiles are unreadable"; return 1; }
  if [ "$json" = 1 ]; then printf '%s\n' "$j"; else models_section "$(now)" "$by" | sed '1,4d'; fi
}

# skills_json <now>: per skill, the queue items finished in the last BENCH_QUEUE_DAYS days whose
# sessions ran it (outcome rows' uses.skills, and uses.slash naming a dir in BENCH_SKILLS_DIR, so a
# dispatched /one-shot counts), joined to what came of them. Landed, unrated and the CI columns read
# as in models_json; the other columns and the two extra rows: the fleet-bench skill, `skills`.
skills_json() {
  local since reds read=true names REDS_DAYS=$BENCH_QUEUE_DAYS; since=$(( $1 - BENCH_QUEUE_DAYS * 86400 ))
  reds=$(reds_json "$1") || read=false   # reds_json said why; the reds columns read ?, the rest stands
  names=$(find -L "$BENCH_SKILLS_DIR" -mindepth 2 -maxdepth 2 -name SKILL.md 2>/dev/null \
    | awk -F/ '{print $(NF-1)}' | jq -Rsc 'split("\n") | map(select(. != ""))')
  jq -cn --argjson days "$BENCH_QUEUE_DAYS" --argjson names "$names" --argjson read "$read" \
     --slurpfile items <(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$since" +%F)" 2>/dev/null) \
     --slurpfile o <(outcomes_newest | jq -cs 'map({key: .session_id, value: {uses, prs}}) | from_entries') \
     --slurpfile reds <(printf '%s\n' "$reds" | jq -cs 'map(select(.slug and (.cleanup | not)) | {key: .slug, value: .outcome}) | from_entries') \
     --slurpfile ci <([ ! -s "$CI" ] || jq -c 'select(.repo and .number)' "$CI" 2>/dev/null) "$JQ_LIB"'
    def bare: sub("^[^:]+:"; "");
    ($o[0] // {}) as $o | ($reds[0] // {}) as $r | ($ci | INDEX(itemkey)) as $cix
    | ($items | map(prkeys as $pk | (sids | map($o[.] // empty)) as $rows
        | {outcome, landed: landed, pk: $pk,
           skills: ([$rows[] | (.uses.skills // {} | keys[] | bare), (.uses.slash // {} | keys[] | bare | select(IN($names[])))] | unique),
           reverted: any($rows[] | .prs // [] | .[]; .reverted == true and (itemkey | IN($pk[]))),
           tried: ((.fix_tries // "") != ""), red: $r[.slug]})) as $done
    | def score($name; $it):
        ($it | map(select(.outcome != "cancelled"))) as $n
        | ($n | map(select(.landed))) as $l
        | ($n | map(select(rated)) | length) as $rated
        | [$l | map(.pk[]) | unique[] | $cix[.] // empty] as $cr
        | ($cr | map(select(ran_gate))) as $ran
        | ($n | map(select(.tried))) as $tried
        | ($n | map(select(.red == "fixed"))) as $rok
        | ($n | map(select(.red | IN("still red", "came back")))) as $rbad
        | {skill: $name, items: ($n | length), cancelled: (($it | length) - ($n | length)),
           landed: ($l | length), rated: $rated, landed_rate: ratio($l | length; $rated),
           failed: ($n | map(select(.outcome == "failed")) | length),
           held: ($l | map(select(.reverted | not)) | length), held_rate: ratio($l | map(select(.reverted | not)) | length; $l | length),
           ci_prs: ($cr | length), ci_red_per_pr: ratio($cr | map(.ci_red // 0) | add // 0; $cr | length),
           gated: ($ran | length), first_pass: ($ran | map(select(first_try)) | length),
           first_pass_share: ratio($ran | map(select(first_try)) | length; $ran | length),
           fix_tried: ($tried | length), fixed: ($tried | map(select(.landed)) | length),
           fixed_rate: ratio($tried | map(select(.landed)) | length; $tried | length),
           reds: (if $read then ($rok + $rbad) | length else null end), reds_held: (if $read then $rok | length else null end),
           reds_held_rate: (if $read then ratio($rok | length; ($rok + $rbad) | length) else null end)};
      {days: $days,
       skills: ([score("all items"; $done)]
         + ($done | map(.skills[]) | unique | map(. as $s | score($s; $done | map(select(.skills | index($s))))) | sort_by(-.items, .skill))
         + [score("none recorded"; $done | map(select(.skills == [])))])}'
}

cmd_skills() {
  local j json=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --days) [[ "${2:-}" =~ ^[1-9][0-9]*$ ]] || { say "skills: --days takes a day count"; return 2; }
              BENCH_QUEUE_DAYS=$2; shift 2 ;;
      *) say "usage: fleet-bench skills [--days N] [--json]"; return 2 ;;
    esac
  done
  j=$(skills_json "$(now)") || { say "the queue, the outcomes or the run-type profiles are unreadable"; return 1; }
  if [ "$json" = 1 ]; then printf '%s\n' "$j"; return 0; fi
  echo "Queue items finished in the last ${BENCH_QUEUE_DAYS} days, by each skill their sessions ran (outcome rows' Skill calls and skill slash commands). Each ratio carries its count: held is landed with its PR not reverted, CI red is red CI runs per landed PR with a pr-ci row, first pass the share of those green at the gate first time, fixed is landed after a fix-ci try, reds held is a red fix that \`fleet-bench reds\` reads fixed (? when it cannot be read). Counts, not a grade: skills ran different tasks."
  echo
  echo "| Skill | Items | Cancelled | Landed | Failed | Held | CI red | First pass | Fixed after fix-ci | Reds held |"
  echo "|---|---|---|---|---|---|---|---|---|---|"
  jq -r 'def c($r; $a; $b): if $b == 0 then "-" else "\($r) (\($a)/\($b))" end;
    .skills[] | "| \(.skill) | \(.items) | \(.cancelled) | \(c(.landed_rate; .landed; .rated)) | \(.failed) | \(c(.held_rate; .held; .landed)) | \(if .ci_prs == 0 then "-" else "\(.ci_red_per_pr) (\(.ci_prs) PRs)" end) | \(c(.first_pass_share; .first_pass; .gated)) | \(c(.fixed_rate; .fixed; .fix_tried)) | \(if .reds == null then "?" else c(.reds_held_rate; .reds_held; .reds) end) |"' <<<"$j"
}

# landed_events -> the ingest record's events that say where a row came from or what it is for
# (added, filed, tagged), one {action, from, id, ts, by, origin, why, text} a line; rc 1 unreadable
landed_events() {
  [ -r "$BENCH_INGEST" ] || return 1
  { grep -hE '"action":"(added|filed|tagged)"' "$BENCH_INGEST" || :; } \
    | jq -Rc 'fromjson? | select((.id // "") != "" and (.from // "") != "") | {action, from, id, ts, by, origin, why, text}'
}

# landed_json <now> <project>: every queue item of the project finished ok with a PR in the last
# LANDED_DAYS, each tagged with what it is, where its row came from and what it was for, then scored
# by those three. kind is the item's type (the row grammar's, which agent-queue add records), else plan
# phase for an item of a plan chain, else untyped. source is its board row's (row_source, the rule inflow counts by; no row). target
# is the first that holds: kpi (a claim in effect.jsonl names its row or item:<slug>, or the row carried
# #kpi/), red (a red item: its red tag, a red( task, or a reds row), requested (#requested or
# #why/requested), why/<reason> (the last #why/ the row carried), none. The row's tags are folded from
# its ingest events in order: the text an add or file wrote, then each tagged event's +# and -#.
# Per group: landed, share, dollars (gateway beats list, as in models_json) and their share, held (no
# outcome row says its PR was reverted), the KPI claims and their verdicts, and the reds and how they
# ended (`reds`; null when reds cannot be read). Counted, never judged.
landed_json() {
  local t="$1" p="$2" since items reds read=true REDS_DAYS=$LANDED_DAYS
  since=$(( t - LANDED_DAYS * 86400 ))
  [ -r "$BENCH_INGEST" ] || { say "landed: the ingest record cannot be read ($BENCH_INGEST)"; return 1; }
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$since" +%F)" 2>/dev/null) \
    || { say "landed: the queue's done items cannot be read ($BENCH_DONE_ITEMS_CMD)"; return 1; }
  # reds_items reads the done items by the day they finished, the same days as above
  reds=$(reds_json "$t") || read=false   # reds_json said why; the reds columns read null, the rest stands
  jq -cn --arg p "$p" --argjson days "$LANDED_DAYS" --argjson read "$read" --argjson since "$since" --argjson t "$t" \
     --slurpfile items <(printf '%s\n' "$items") \
     --slurpfile ev <(landed_events) \
     --slurpfile o <(outcomes_newest | jq -cs 'map({key: .session_id, value: (.prs // [])}) | from_entries') \
     --slurpfile eff <(effect_lines | jq -c 'select(.subject and .kpi)') \
     --slurpfile reds <(printf '%s\n' "$reds" | jq -c 'select(.slug and (.cleanup | not)) | {slug, outcome}') "$JQ_LIB"'
    def sids: (.sessions // "") | split(" ") | map(select(. != ""));
    def usd: [.gateway_cost_usd, .cost_usd] | map(select(. != null and . != "") | tonumber? ) | first;
    def tagset: [scan("#(why/[a-z-]+|kpi/[a-z0-9_]+|requested)\\b") | .[0]];
    # in the order the row took them, the newest last, so the last #why/ is the one it carries now
    def fold: reduce (sort_by(.ts)[]) as $e ([];
      if $e.action == "tagged" then ($e.why // "" | [scan("\\+#(why/[a-z-]+|kpi/[a-z0-9_]+|requested)\\b") | .[0]]) as $add
        | (. - $add - ($e.why // "" | [scan("-#(why/[a-z-]+|kpi/[a-z0-9_]+|requested)\\b") | .[0]])) + $add
      else ($e.text // "" | tagset) as $add | (. - $add) + $add end);
    ($o[0] // {}) as $o
    | ($reds | map({key: .slug, value: .outcome}) | from_entries) as $red
    | ($ev | group_by("\(.from):\(.id)") | map({key: "\(.[0].from):\(.[0].id)", value: .}) | from_entries) as $by
    # the first id the record minted, per project and id prefix: a triage file can carry the id of another board
    | def series: "\(.from):\(.id | sub("-[0-9]+$"; ""))";
      ($ev | map(select(.action == "added" or .action == "filed")) | group_by(series)
        | map({key: (.[0] | series), value: (map(.id | id_num | numbers) | min)}) | from_entries) as $logged
    | ([$ev[] | .ts[0:10]] | min) as $began
    | ($eff | map(select(.type == "claim"))) as $claims
    | ($eff | map(select(.type == "verdict")) | group_by([.subject, .kpi]) | map({key: "\(.[0].subject) \(.[0].kpi)", value: (sort_by(.at) | last | .verdict)}) | from_entries) as $verdict
    | [$items[] | select(.project == $p and landed)
       | select(.finished | ep | . != null and . >= $since and . <= $t)
       | . as $it | (rowkey // "") as $rk | ($rk | split(":")) as [$rp, $rid]
       | ($by[$rk] // []) as $evs
       | ($evs | map(select(.action == "added" or .action == "filed")) | sort_by(.ts) | first) as $first
       | ($evs | fold) as $tags
       | ([$claims[] | select(.subject == $rid or .subject == "item:\($it.slug)")] | unique_by(.kpi)
          | map({kpi, verdict: ($verdict["\(.subject) \(.kpi)"] // "pending")})) as $kc
       | ((.tags // "" | split(" ") | index("red")) != null or (.task // "" | test("^red\\(")) or $red[.slug] != null) as $isred
       | ([$tags[] | select(startswith("why/"))] | last) as $why
       | prkeys as $pk
       | {slug, row: (if $rk == "" then null else $rk end), pr, finished,
          kind: (if (.type // "") != "" then .type elif (.plan // "") != "" then "plan phase" else "untyped" end),
          source: (if $rk == "" then "no row" else row_source($first; null; $logged[{from: $rp, id: $rid} | series] // 0; $rid) end),
          target: (if ($kc | length) > 0 or any($tags[]; startswith("kpi/")) then "kpi"
                   elif $isred then "red"
                   elif ($tags | index("requested")) or $why == "why/requested" then "requested"
                   elif $why != null then $why else "none" end),
          cost_usd: usd, work_min: (.work_min // "" | tonumber? // null),
          reverted: any(sids[] | $o[.] // [] | .[]; .reverted == true and (itemkey | IN($pk[]))),
          kpis: $kc, red: (if $isred then $red[.slug] // "unread" else null end)}] as $rows
    | ($rows | length) as $n | ($rows | map(.cost_usd // 0) | add // 0) as $usd
    | def score($k): group_by(.[$k]) | map(. as $g | ($g | map(.cost_usd // 0) | add) as $c
        | {($k): $g[0][$k], landed: length, share: ratio(length; $n), cost_usd: ($c | round2), cost_share: ratio($c; $usd),
           priced: ($g | map(select(.cost_usd != null)) | length),
           held: ($g | map(select(.reverted | not)) | length), reverted: ($g | map(select(.reverted)) | length),
           kpi_claims: ($g | map(.kpis[]) | length),
           kpi_improved: ($g | map(.kpis[] | select(.verdict == "improved")) | length),
           kpi_regressed: ($g | map(.kpis[] | select(.verdict == "regressed")) | length),
           kpi_pending: ($g | map(.kpis[] | select(.verdict == "pending")) | length),
           reds: ($g | map(select(.red != null)) | length),
           reds_fixed: (if $read then $g | map(select(.red == "fixed")) | length else null end),
           reds_back: (if $read then $g | map(select(.red | IN("still red", "came back"))) | length else null end)})
        | sort_by(-.landed, .[$k]);
      {project: $p, days: $days, ingest_since: $began, landed: $n, cost_usd: ($usd | round2),
       priced: ($rows | map(select(.cost_usd != null)) | length), reds_read: $read,
       by_kind: ($rows | score("kind")), by_source: ($rows | score("source")), by_target: ($rows | score("target")),
       rows: $rows}'
}

# landed [--project P] [--days N] [--json]: what the work that landed was, where it came from, what it
# was for, what it cost and what of it held (landed_json), one table per split
cmd_landed() {
  local j json=0 p=agent-runtime
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --project) p=${2:-}; [ -n "$p" ] || { say "landed: --project needs a name"; return 2; }; shift 2 ;;
      --days) [[ "${2:-}" =~ ^[1-9][0-9]*$ ]] || { say "landed: --days takes a day count"; return 2; }
              LANDED_DAYS=$2; shift 2 ;;
      *) say "usage: fleet-bench landed [--project P] [--days N] [--json]"; return 2 ;;
    esac
  done
  j=$(landed_json "$(now)" "$p") || return 1
  if [ "$json" = 1 ]; then printf '%s\n' "$j"; return 0; fi
  jq -r 'def c($a; $b): if $b == 0 then "-" else "\($a)/\($b)" end;
    def kpi: if .kpi_claims == 0 then "-" else "\(.kpi_claims) (\(.kpi_improved) improved, \(.kpi_regressed) regressed, \(.kpi_pending) pending)" end;
    def reds: if .reds == 0 then "-" elif .reds_fixed == null then "\(.reds) (?)" else "\(.reds) (\(.reds_fixed) fixed, \(.reds_back) red again)" end;
    def table($k; $name; $rows):
      "", "By \($name):", "",
      "| \($name | ascii_downcase) | Landed | Share | Cost | Cost share | Held | KPI claims | Reds |",
      "|---|---|---|---|---|---|---|---|",
      ($rows[] | "| \(.[$k]) | \(.landed) | \(.share // "-") | $\(.cost_usd) | \(.cost_share // "-") | \(c(.held; .landed)) | \(kpi) | \(reds) |");
    "landed \(.project): \(.landed) items finished ok with a PR in the last \(.days) days, $\(.cost_usd) (\(.priced) priced). Source reads the ingest record, which starts \(.ingest_since // "nowhere"): a row filed before it is pre-log.",
    table("kind"; "Kind"; .by_kind), table("source"; "Source"; .by_source), table("target"; "Target"; .by_target)' <<<"$j"
}

# source_attr <now> -> every claude-acct source over the last BENCH_QUEUE_DAYS, and which source each
# session and landed item spent from. Points and list dollars come from VictoriaMetrics (vm_map), since
# Prometheus keeps about 2 days and the landed counts cover the whole window. Points are percent points of a source's own window: the sum of
# every 15-minute rise in its published used percent (a reset is a fall, so it adds nothing, and the
# step it falls in loses what was spent after it). A pool's points hold its keys' spend, so its landed
# counts its keys' items too. A session
# is on its harness's harnesses.json `source`, or for claude and a harness with no source (claude-cloud)
# on its account (the outcome row's config dir); an item on its agent's source, its `account:`, else its
# sessions'. An item on none is counted by why (unattributed_why): it names no session, none of its
# sessions has an outcome row yet (a hand session's lands when it ends), or their rows name no
# account. A session's share of its
# source's points is its share of the tokens all of that source's sessions in the window used: an
# estimate, and the only per-session measure every harness records; tokens_total is the session's
# whole life, so one that began before the window is over-weighted. Dollars: a Claude account's are
# Claude Code's list-price cost counter by login email (null with no email), a dollar-capped source's are its points of
# its budget (metered at the gateway), and a Codex or agy source's are the sum of its priced sessions' outcome
# cost_usd: the harnesses.json price table, applied once by agentctl-session-outcomes, which
# `agent-usage budget` sums too (burn's other_harness). Each part that cannot be read is null.
source_attr() {
  local t="$1" days="$BENCH_QUEUE_DAYS" since rows pts first usd hs holds
  [ -z "${SOURCE_ATTR_JSON:-}" ] || { printf '%s\n' "$SOURCE_ATTR_JSON"; return 0; }   # the scorecard reads it once
  since=$(( t - days * 86400 ))
  rows=$($BENCH_SOURCES_CMD 2>/dev/null | jq -ce 'arrays' 2>/dev/null) || rows=null
  pts=$(vm_map account "sum by (account) (sum_over_time((clamp_min(max by (account) (claude_account_week_used_percent) - max by (account) (claude_account_week_used_percent offset ${BENCH_POINTS_STEP_MIN}m), 0))[${days}d:${BENCH_POINTS_STEP_MIN}m]))" "$t" 2>/dev/null) || pts=null
  # the earliest sample each account has in the window: a series younger than the window sums fewer days of rises
  first=$(vm_map account "min by (account) (tfirst_over_time(claude_account_week_used_percent[${days}d]))" "$t" 2>/dev/null) || first=null
  holds=null
  [ "$rows" = null ] || holds=$($BENCH_HOLDS_CMD 2>/dev/null | jq -ce 'objects' 2>/dev/null) || holds=null
  usd=$(vm_map user_email "sum by (user_email) (increase(claude_code_cost_usage_USD_total[${days}d]))" "$t" 2>/dev/null) || usd=null
  hs=$(jq -ce '.harnesses // {} | map_values(.source)' "$BENCH_HARNESSES" 2>/dev/null) || hs='{}'
  jq -cn --argjson rows "${rows:-null}" --argjson pts "${pts:-null}" --argjson first "${first:-null}" --argjson usd "${usd:-null}" --argjson hs "$hs" --argjson holds "${holds:-null}" \
     --argjson since "$since" --argjson t "$t" --argjson days "$days" --argjson step "$BENCH_POINTS_STEP_MIN" \
     --slurpfile o <(outcomes_newest) \
     --slurpfile items <(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$since" +%F)" 2>/dev/null) "$JQ_LIB"'
    def dirkey: if (.dir // "") == "" then "claude" else .dir | sub("/+$"; "") | split("/") | last | ltrimstr(".") end;
    ($rows // []) as $R
    | ([$R[] | select(.kind == "claude") | {key: dirkey, value: .name}, {key: .name, value: .name}] | from_entries) as $acct
    | def acct: (. // "") as $a | $acct[if $a == "default" then "claude" else ($a | sub("/+$"; "") | split("/") | last) // "" | ltrimstr(".") end];
      def on: (.harness // "claude") as $h | if $h == "claude" then .account | acct else $hs[$h] // (.account | acct) end;
      ($o | INDEX(.session_id)) as $os
    | ($o | map(select((.updated_epoch // 0) > $since and .updated_epoch <= $t)
              | {sid: .session_id, src: on, w: (.tokens_total // 0), usd: .cost_usd} | select(.src))) as $ws
    | ($ws | group_by(.src) | map({key: .[0].src, value: (map(.w) | add)}) | from_entries) as $wsum
    | ($ws | map(select(.usd != null)) | group_by(.src) | map({key: .[0].src, value: (map(.usd) | add)}) | from_entries) as $priced
    | ($ws | map({key: .sid, value: {source: .src,
        points: (if $pts[.src] == null or ($wsum[.src] // 0) == 0 then null else $pts[.src] * .w / $wsum[.src] end)}}) | from_entries) as $sess
    | def item_src: (.agent // "claude") as $h | (.account // "") as $a
        | sids as $ids
        | if $h != "claude" then $hs[$h] // (.account | acct)
          else (.account | acct) // ([$ids[] | $os[.] // empty | on // empty] | first) end
        | {src: ., why: (if . != null then null elif $a != "" then "unknown_account" elif $ids == [] then "no_session"
                         elif any($ids[]; $os[.] != null) then "no_account" else "no_outcome" end)};
      [$items[] | select(landed) | item_src] as $L
    | ($L | map(.src)) as $landed
    | ($R | map({key: .name, value: .parent}) | from_entries) as $parent
    | {days: $days, read: {sources: ($rows != null), points: ($pts != null), points_start: ($first != null), usd: ($usd != null), holds: ($holds != null)}, sessions: $sess,
       unattributed: ($landed | map(select(. == null)) | length),
       unattributed_why: ($L | map(.why // empty) | group_by(.) | map({key: .[0], value: length}) | from_entries),
       sources: [$R[] | .name as $n | ($pts[$n] | if . == null then . else round2 end) as $p
         | (if .usd_max != null then (if $p == null then null else $p * .usd_max / 100 end)
            elif .kind == "claude" then (if $usd == null or (.email // "") == "" then null else $usd[.email] // 0 end)
            elif .kind == "codex" or .kind == "agy" then $priced[$n]
            else null end) as $d
         | ([$landed[] | select(. == $n or $parent[. // ""] == $n)] | length) as $l
         | (if $first[$n] == null then null else ([($t - $first[$n]) / 86400, $days] | min) end) as $span
         | {name: $n, kind, parent, used: .week_used, hold: ($holds[$n] // null), points: $p,
            points_days: ($span | if . == null then . else round2 end),
            points_short: ($span != null and $span < $days - $step / 1440),
            usd: ($d | if . == null then . else round2 end),
            usd_src: (if .usd_max != null then "gateway" elif .kind == "claude" or .kind == "codex" or .kind == "agy" then "list" else null end),
            landed: $l,
            usd_per_point: (if $d == null or ($p // 0) <= 0 then null else ($d / $p | round2) end),
            prs_per_point: (if ($p // 0) <= 0 then null else ratio($l; $p) end),
            points_per_pr: (if $p == null or $l == 0 then null else ($p / $l | round2) end)}]}'
}

# sources_json <now> -> source_attr without the per-session map; rc 1 when the sources are unreadable
sources_json() {
  source_attr "$1" | jq -ce 'select(.read.sources) | del(.sessions)'
}

# sources_section <now>: the sources table, in the scorecard
sources_section() {
  local j
  echo "## Sources"
  echo
  echo "Every model source \`claude-acct\` lists, over the last ${BENCH_QUEUE_DAYS} days. Points are percent points of the source's own window used (the sum of its rises), so a plan and a budget compare in one unit; a key spends inside its parent pool, so the pool's points hold its keys'. Dollars: list is the API list price, no money paid on a plan (Claude Code's own counter for a Claude account, the harnesses.json price table for Codex and agy, which has none yet, so agy reads -), gateway is metered spend. Landed is queue items done ok with a PR, by the source they ran on. Dollars and PRs per point say what a point of each source buys: the number a purchase is decided on."
  echo
  j=$(sources_json "$1") || { echo "- sources: ? (claude-acct status unreadable)"; return 0; }
  sources_table "$j"
}

# sources_table <sources json>: the table sources prints and the scorecard carries
sources_table() {
  jq -r 'def d: if . == null then "-" else tostring end;
    .days as $days
    | def pd($s): d as $v | if $v == "-" or ($s.points_short | not) then $v else "\($v) (\($s.points_days)d of \($days))" end;
    (if .read.points then empty else "- points: ? (VictoriaMetrics unreadable)", "" end),
    (if .read.points and (.read.points_start | not) then "- points window: ? (first-sample read failed, so a short series is not marked)", "" else empty end),
    (if .read.holds then empty else "- holds: ? (fleet-dispatch provider-holds unreadable, so a held source reads as free)", "" end),
    "| Source | Kind | Used now | Hold | Points | Dollars | Landed | $ per point | PRs per point | Points per PR | Parent |",
    "|---|---|---|---|---|---|---|---|---|---|---|",
    (.sources[] | . as $s | "| \(.name) | \(.kind) | \(.used | if . == null then "-" else "\(. | floor)%" end) | \(.hold // "-") | \(.points | pd($s)) | \(if .usd == null then "-" else "$\(.usd) \(.usd_src)" | if $s.usd_src == "gateway" then pd($s) else . end end) | \(.landed) | \(.usd_per_point | if . == null then . else "$\(.)" end | pd($s)) | \(.prs_per_point | pd($s)) | \(.points_per_pr | pd($s)) | \(.parent // "-") |"),
    (if .unattributed > 0 then "", "- landed on no source: \(.unattributed) (" + ([(.unattributed_why // {}) | to_entries[]
        | "\(.value) " + ({no_session: "name no session", no_outcome: "whose sessions have no outcome row yet (a hand session'"'"'s lands when it ends)",
                           no_account: "whose sessions'"'"' outcome rows name no account",
                           unknown_account: "whose account is no source'"'"'s"}[.key] // .key)] | join(", ")) + ")" else empty end)' <<<"$1"
}

cmd_sources() {
  local j json=0
  case "${1:-}" in
    '') ;;
    --json) json=1 ;;
    *) say "usage: fleet-bench sources [--json]"; return 2 ;;
  esac
  j=$(sources_json "$(now)") || { say "the sources are unreadable (claude-acct status)"; return 1; }
  if [ "$json" = 1 ]; then printf '%s\n' "$j"; else sources_table "$j"; fi
}

# sizes_json <now> -> the size calibration and per-kind cycle time over BENCH_SIZES_DAYS: each
# done item (cancelled left out) joined through its `row:` to that row on its project's roadmap,
# which gives the size, the weight and the kind (the item's own `type:` when no row is found).
# A size is calibrated at BENCH_SIZES_MIN or more items with work_min; its measured weight is its
# median work over the median of the calibrated weight-1 size with the most items. Percentiles
# are nearest rank. .bands is the median work of each #pts band (s, m, l: notes-cli
# epics::POINTS) over the items closed ok in the last BENCH_BANDS_DAYS whose row carries #pts (a
# bare #size/ tag is not scored by the size rubric, and most closes have only that), whether they
# climb: inverted when l is not slower than m or m not slower than s (a tie counts), each pair
# read only when both its bands have BENCH_SIZES_MIN items; thin when no pair is out of order
# but a band is under that.
# the size rubric's minutes (.config/inbox-size/prompt.md, agentctl-inbox-triage) are provisional on that order.
sizes_json() {
  local since bands_since rows projects p items
  since=$(( $1 - BENCH_SIZES_DAYS * 86400 )) bands_since=$(( $1 - BENCH_BANDS_DAYS * 86400 ))
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$(( since < bands_since ? since : bands_since ))" +%F)" 2>/dev/null | jq -cs .) || return 1
  projects=$(jq -r '.[].row // empty | select(test(":")) | split(":")[0]' <<<"$items" | sort -u)
  # the roadmaps go in as a file: a big project's is past the length of one argument
  rows=$(for p in $projects; do
      $BENCH_ROADMAP_CMD "$p" --json 2>/dev/null | jq -c --arg p "$p" 'arrays | .[].rows[]? | {key: "\($p):\(.id)", value: ({size, weight, kind} + if has("pts") then {pts} else {} end)}'
    done | jq -cs 'from_entries')
  jq -cn --argjson days "$BENCH_SIZES_DAYS" --argjson bdays "$BENCH_BANDS_DAYS" --argjson min "$BENCH_SIZES_MIN" \
     --argjson since "$since" --argjson bsince "$bands_since" \
     --slurpfile items <(printf '%s\n' "$items") --slurpfile rows <(printf '%s\n' "$rows") "$JQ_LIB"'
    def pct($p): sort | if length == 0 then null else .[((length * $p) | ceil) - 1] end;
    def hours: if . == null then null else (. / 3600 * 10 | round / 10) end;
    $rows[0] as $R
    | [$items[0][] | select(.status != "cancelled") | ((.finished | epoch) // 0) as $fin
       | ($R[.row // ""]) as $r
       | {fin: $fin, ok: (.status == "ok"), size: ($r.size // ""), pts: $r.pts, weight: $r.weight, kind: ($r.kind // .type // "untyped" | if . == "" then "untyped" else . end),
          landed: landed,
          work: (.work_min // "" | tonumber? // null),
          cycle: (if (.started | epoch) and (.finished | epoch) then (.finished | epoch) - (.started | epoch) else null end),
          lead: (if (.queued | epoch) and (.finished | epoch) then (.finished | epoch) - (.queued | epoch) else null end)}] as $read
    | ($read | map(select(.fin >= $since))) as $all
    | ($all | map(select(.work != null))) as $timed
    | ($timed | map(select(.size != "")) | group_by(.size)
       | map({size: .[0].size, weight: .[0].weight, n: length, calibrated: (length >= $min),
              work_p50: (map(.work) | pct(0.5)), work_p75: (map(.work) | pct(0.75))})) as $sz
    | ($sz | map(select(.calibrated and .weight == 1)) | sort_by(-.n) | first) as $base
    | ($read | map(select(.fin >= $bsince and .ok and .work != null and .pts != null)) as $bt
       | ["s", "m", "l"] | map(. as $k | $bt | map(select(.size == $k) | .work) | {key: $k, value: {n: length, p50: pct(0.5)}})
       | from_entries) as $b
    | {days: $days, min_n: $min, base: ($base.size // null),
       sizes: ($sz | sort_by(.weight, .size) | map(. + {
         per_point: (if .calibrated then (.work_p50 / .weight * 10 | round / 10) else null end),
         measured_weight: (if .calibrated and $base != null and $base.work_p50 > 0 then (.work_p50 / $base.work_p50 * 10 | round / 10) else null end)})),
       unsized: ($timed | map(select(.size == "")) | length),
       kinds: ($all | group_by(.kind) | map({kind: .[0].kind, done: length, landed: (map(select(.landed)) | length),
         work_p50: (map(.work // empty) | pct(0.5)),
         cycle_p50_h: (map(.cycle // empty) | pct(0.5) | hours), cycle_p90_h: (map(.cycle // empty) | pct(0.9) | hours),
         lead_p50_h: (map(.lead // empty) | pct(0.5) | hours)}) | sort_by(-.done, .kind)),
       bands: ($b + {days: $bdays,
         thin: ["s", "m", "l"] | map(select($b[.].n < $min)),
         out_of_order: [["s", "m"], ["m", "l"]] | map(. as [$lo, $hi]
           | select($b[$lo].n >= $min and $b[$hi].n >= $min and $b[$hi].p50 <= $b[$lo].p50) | "\($hi) not slower than \($lo)")}
         | .status = (if ($R | length) > 0 and ($R | [.[] | has("pts")] | any | not) then "unreadable" elif (.out_of_order | length) > 0 then "inverted" elif (.thin | length) > 0 then "thin" else "ok" end))}'
}

# bands_line <sizes json>: its .bands as the one scorecard and probe row
bands_line() {
  jq -r '.min_n as $min | .bands | def b($k): "\($k) \(.[$k].p50 // "-") min (\(.[$k].n))";
    "- work p50 by #pts band, last \(.days)d of closes: \(b("s")), \(b("m")), \(b("l")): "
    + if .status == "inverted" then "inverted, " + (.out_of_order | join(", ")) else "" end
    + if (.thin | length) > 0 then (if .status == "inverted" then "; " else "" end) + "too few to order \(.thin | join(", ")) (under \($min))" else "" end
    + if .status == "ok" then "climbs" elif .status == "unreadable" then "unreadable, no roadmap row carries pts (the notes binary predates it)" else "" end' <<<"$1"
}

# sizes_section <now>: the size calibration, the band row and the per-kind cycle time, in the scorecard
sizes_section() {
  local j
  echo "## Sizes and kinds"
  echo
  echo "Queue items finished in the last ${BENCH_SIZES_DAYS} days, joined through their \`row:\` to the row's size and kind on its roadmap. Work is the items' work_min (minutes a session was working). A size is calibrated at ${BENCH_SIZES_MIN} or more items; its measured weight is its median work over the base size's, to set beside the weight the rollups use. Cycle is started to finished, lead is queued to finished."
  echo
  j=$(sizes_json "$1") || { echo "- sizes: ? (the done queue items are unreadable)"; return 0; }
  sizes_tables "$j"
}

# sizes_tables <sizes json>: the size table, the band row and the kind table
sizes_tables() {
  jq -r 'def d: if . == null then "-" else tostring end;
    "| Size | Weight | Items | Work p50 min | Work p75 min | Min per point | Measured weight |",
    "|---|---|---|---|---|---|---|",
    (.min_n as $m | .sizes[] | "| \(.size) | \(.weight) | \(.n) | " + (if .calibrated
       then "\(.work_p50) | \(.work_p75) | \(.per_point) | \(.measured_weight | d) |"
       else "- | - | - | too few (\(.n) of \($m)) |" end)),
    "",
    "- base size: \(.base // "none calibrated"); items with work_min and no sized row: \(.unsized)"' <<<"$1"
  bands_line "$1"
  echo
  jq -r 'def d: if . == null then "-" else tostring end;
    "| Kind | Done | Landed | Work p50 min | Cycle p50 h | Cycle p90 h | Lead p50 h |",
    "|---|---|---|---|---|---|---|",
    (.kinds[] | "| \(.kind) | \(.done) | \(.landed) | \(.work_p50 | d) | \(.cycle_p50_h | d) | \(.cycle_p90_h | d) | \(.lead_p50_h | d) |")' <<<"$1"
}

# sizes [--json|--check]: --check prints the band row and exits 1 when it is inverted, 2 when the
# closes are unreadable. A thin window (a band under BENCH_SIZES_MIN items) exits 0, unlike
# startup --check's blind recorder: a quiet week leaves the rubric unmeasured, not wrong.
cmd_sizes() {
  local j
  case "${1:-}" in ""|--json|--check) ;; *) say "usage: fleet-bench sizes [--json|--check]"; return 2 ;; esac
  j=$(sizes_json "$(now)") || { say "sizes: the done queue items are unreadable"; [ "${1:-}" = --check ] && return 2; return 1; }
  case "${1:-}" in
    '') sizes_tables "$j" ;;
    --json) printf '%s\n' "$j" ;;
    --check)
      bands_line "$j" || return 2
      case "$(jq -r .bands.status <<<"$j")" in ok|thin) return 0 ;; inverted) return 1 ;; *) return 2 ;; esac ;;
  esac
}

# kpi_past <json>: one line per KPI in it past its threshold, and exit 1 when any is: what each
# --check prints.
kpi_past() {
  jq -re 'to_entries | map(select(.value.status == "past")
    | "\(.key) \(.value["7d"]) (\(.value.bound) \(.value.threshold))") | if length == 0 then empty else .[] end' <<<"$1" && return 1
  return 0
}

cmd_kpi() {
  local json=0 vitals=0 at='' trend='' check='' re='' t
  local KPI_CHECK_CHAIN   # unset: kpi_now counts the chain now (ledger_counts)
  local KPI_CHECK_COUNTS   # the chain count a --check read for its KPI_CHECK_CHAIN keys
  local usage="usage: fleet-bench kpi [--json] [--vitals | --at T | --trend DAYS | --check [ERE]]"
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1 ;;
      --vitals) vitals=1 ;;
      --at) at="${2:?--at needs a time}"; shift ;;
      --trend) trend="${2:?--trend needs a day count}"; shift ;;
      --check) check=1; if [ $# -gt 1 ] && [[ "$2" != --* ]]; then re=$2; shift; fi ;;
      *) say "$usage"; return 2 ;;
    esac
    shift
  done
  [ -z "$check" ] || [ -z "$at$trend" ] || { say "$usage"; return 2; }
  [ "$vitals" = 0 ] || [ -z "$at$trend$check" ] || { say "$usage"; return 2; }
  t=$(now)
  [ -z "$at" ] || t=$(throughput_epoch "$at") || { say "kpi: cannot read the time $at"; return 2; }
  if [ -n "$trend" ]; then
    [[ "$trend" =~ ^[1-9][0-9]*$ ]] || { say "kpi: --trend takes a day count"; return 2; }
    local rows; rows=$(kpi_trend "$t" "$trend") || return 1
    if [ "$json" = 1 ]; then printf '%s\n' "$rows"; return 0; fi
    jq -rs '(.[0] | keys_unsorted) as $k | ($k | join(" | ") | "| \(.) |"), ($k | map("---") | join("|") | "|\(.)|"),
      (.[] | [.[$k[]] | if . == null then "-" else tostring end] | join(" | ") | "| \(.) |")' <<<"$rows"
    return 0
  fi
  # a --check is a Sentinel probe: the chain KPIs its ERE names read the pass's chain count (chain_snapshot), which
  # ledger_counts prints under kpi_now; one that failed (a lock wait past CHAIN_LOCK_WAIT_S) is no reading, so the
  # check below says unreadable. An ERE jq cannot read counts now and fails at the filter below.
  if [ -n "$check" ]; then
    KPI_CHECK_CHAIN=$(jq -rn --arg re "$re" --arg k "$KPI_CHAIN" '[$k | splits(" ") | select(test($re))] | join(" ")' 2>/dev/null) || unset KPI_CHECK_CHAIN
    # shellcheck disable=SC2086  # KPI_CHECK_CHAIN is a space-separated key list
    [ -z "${KPI_CHECK_CHAIN:-}" ] || KPI_CHECK_COUNTS=$(with_reads chain_snapshot "$t" $KPI_CHECK_CHAIN) || KPI_CHECK_COUNTS=''
  fi
  if [ -n "$at" ]; then t=$(kpi_json "$t" "" '{}'); else t=$(kpi_now "$t"); fi || return 1
  if [ -n "$check" ]; then
    # A scope that names no KPI is a typo, not a pass: a watch on it would never trip.
    t=$(jq -c --arg re "$re" 'with_entries(select(.key | test($re)))' <<<"$t") || { say "kpi: --check takes an ERE"; return 2; }
    [ "$t" != "{}" ] || { say "kpi: no KPI matches $re"; return 2; }
    kpi_past "$t" || return 1
    # a chain KPI it could not count is UNKNOWN to Sentinel, never clear (chain_check)
    [ -z "${KPI_CHECK_CHAIN:-}" ] || chain_check "$(jq -c --arg k "$KPI_CHECK_CHAIN" 'with_entries(select(.key | IN($k | splits(" "))))' <<<"$t")" "$KPI_CHECK_COUNTS"
    return
  fi
  if [ "$vitals" = 1 ]; then
    if [ "$json" = 1 ]; then vitals_json "$t"; else vitals_table "$t"; fi
  elif [ "$json" = 1 ]; then jq -c . <<<"$t"; else kpi_table "$t"; fi
}

# inflow_events <project> -> the ingest record's row events of one project's agent lane that say where a row
# came from or how it ended (added, filed, done, settled, dropped, dup, reopened), one JSON object a line.
# rc 1 when the record cannot be read.
inflow_events() {
  [ -r "$BENCH_INGEST" ] || return 1
  { grep -hE '"action":"(added|filed|done|settled|dropped|dup|reopened)"' "$BENCH_INGEST" || :; } \
    | jq -Rc --arg p "$1" 'fromjson? | select(.from == $p and (.id // "") != "" and (.lane == "agent" or .action == "settled"))
        | {action, id, ts, by, origin, why, pr, text}'
}

# inflow [--project P] [--days N] [--json] -- every open agent-lane row of a project attributed to the source
# that filed it, and each source's arrivals per day, how its arrivals ended and the age of its open rows.
cmd_inflow() {
  local project=agent-runtime days=$INFLOW_DAYS json=0 json_flag=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --project) project=${2:?--project needs a name}; shift ;;
      --days) days=${2:?--days needs a number}; shift ;;
      --json) json=1; json_flag=(--json) ;;
      *) say "usage: fleet-bench inflow [--project P] [--days N] [--json]"; return 2 ;;
    esac
    shift
  done
  case "$days" in ""|*[!0-9]*|0) say "inflow: --days is a whole number of days"; return 2 ;; esac
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_inflow --project "$project" --days "$days" "${json_flag[@]}"; return; }
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)' > "$BENCH_READ_CACHE/inflow.board" && [ -s "$BENCH_READ_CACHE/inflow.board" ] \
    || { say "inflow: the board feed cannot be read"; return 1; }
  inflow_events "$project" > "$BENCH_READ_CACHE/inflow.events" || { say "inflow: the ingest record cannot be read ($BENCH_INGEST)"; return 1; }
  jq -rn --arg p "$project" --argjson days "$days" --argjson t "$(now)" --arg json "$json" \
    --slurpfile e "$BENCH_READ_CACHE/inflow.events" --slurpfile f "$BENCH_READ_CACHE/inflow.board" "$JQ_LIB"'
    def day: .[0:10];
    def close_kind: if (.pr // "") != "" or ((.why // "") | test("^pr:|/pull/")) then "closed by PR" else "done, no PR" end;
    # how the row ended after its last reopen: the last closing event, else null. A settled event closes only
    # when it carries a PR (closed on merge proof); the others un-start the row (item failed, cancelled, orphaned)
    def ended($evs):
      ($evs | map(select(.action != "added" and .action != "filed" and (.action != "settled" or (.pr // "") != ""))) | sort_by(.ts | epoch)) as $x
      | ($x | map(.action == "reopened") | rindex(true)) as $r
      | ($x | if $r == null then . else .[$r + 1:] end | map(select(.action != "reopened")) | last)
      | if . == null then null elif .action == "dropped" then "dropped" elif .action == "dup" then "dup"
        elif .action == "settled" then "closed by PR" else close_kind end;
    ($f[0].rows | map(select(.project == $p and .lane == "agent"))) as $rows
    | ($rows | map(select(.state == "open" or .state == "doing"))) as $open
    | ($open | map({key: .id, value: true}) | from_entries) as $isopen
    | ($e | group_by(.id) | map({key: .[0].id, value: .}) | from_entries) as $by
    | ([$e[] | select(.action == "added") | .id | id_num | numbers] | min // 0) as $logged   # a filed event can re-file an old id
    | ([$e[] | select(.action == "added") | .ts | day] | min) as $began_day
    | ([$days, (if $began_day == null then 1 else ((($t - ($began_day + "T12:00:00Z" | fromdateiso8601)) / 86400 | floor) + 1) end)] | min) as $covered
    | def first_ev($evs): ($evs // [] | map(select(.action == "added" or .action == "filed")) | sort_by(.ts | epoch) | first);
      ($open | map(. as $r | first_ev($by[$r.id]) as $f
        | {id: $r.id, source: row_source($f; $r.raw; $logged; $r.id), since: $r.since})) as $censused
    | ($t - $days * 86400 | strflocaltime("%Y-%m-%d")) as $from
    | def age: if (.since // "" | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}$") | not) then null else (($t - (.since + "T12:00:00Z" | fromdateiso8601)) / 86400 | floor) end;
      ([range(0; $days) | ($t - . * 86400) | strflocaltime("%Y-%m-%d")] | reverse) as $dates
    | ([$by | keys[] | . as $id | first_ev($by[$id]) as $first | select($first != null and ($first.ts | day) > $from)
        | {id: $id, day: ($first.ts | day), source: row_source($first; null; $logged; $id),   # a row counts once, on its first event
           end: (if $isopen[$id] then "open" else (ended($by[$id]) // "gone") end)}]) as $arr
    | ($censused | group_by(.source) | map({source: .[0].source, open: length, ids: map(.id),
        age_p50: (map(age | numbers) | median), age_max: (map(age | numbers) | max)})) as $cens
    | ($arr | group_by(.source) | map({source: .[0].source, arrived: length,
        per_day: (length / $covered | round2),
        daily: (. as $g | [$dates[] | . as $d | $g | map(select(.day == $d)) | length]),
        closed_by_pr: (map(select(.end == "closed by PR")) | length), done_no_pr: (map(select(.end == "done, no PR")) | length),
        dropped: (map(select(.end == "dropped")) | length), dup: (map(select(.end == "dup")) | length),
        open: (map(select(.end == "open")) | length), gone: (map(select(.end == "gone")) | length)})) as $arrivals
    | ([$cens[].source, $arrivals[].source] | unique) as $names
    | {project: $p, days: $days, covered_days: $covered, dates: $dates, open_rows: ($open | length), attributed: ($censused | length),
       sources: [$names[] | . as $n | ($cens | map(select(.source == $n)) | first) as $c | ($arrivals | map(select(.source == $n)) | first) as $a
         | {source: $n, open: ($c.open // 0), open_ids: ($c.ids // []), open_age_p50_d: $c.age_p50, open_age_max_d: $c.age_max,
            arrived: ($a.arrived // 0), arrived_per_day: ($a.per_day // 0), daily: ($a.daily // ([range(0; $days) | 0])),
            closed_by_pr: ($a.closed_by_pr // 0), done_no_pr: ($a.done_no_pr // 0), dropped: ($a.dropped // 0), dup: ($a.dup // 0),
            still_open: ($a.open // 0), gone: ($a.gone // 0)}] | sort_by(-.open, -.arrived)}
    | if $json == "1" then . else
      def d: if . == null then "-" else . end;
      "inflow \(.project): \(.open_rows) open agent rows, \(.attributed) attributed to a source; arrivals over the last \(.covered_days) days" + (if .covered_days < .days then " (the record starts there, not \(.days) days ago)" else "" end),
      "| source | open now | open age p50 d | open age max d | arrived | per day | closed by PR | done, no PR | dropped | dup | other | arrivals still open |",
      "|---|---|---|---|---|---|---|---|---|---|---|---|",
      (.sources[] | "| \(.source) | \(.open) | \(.open_age_p50_d | d) | \(.open_age_max_d | d) | \(.arrived) | \(.arrived_per_day) | \(.closed_by_pr) | \(.done_no_pr) | \(.dropped) | \(.dup) | \(.gone) | \(.still_open) |"),
      "| total | \(.sources | map(.open) | add) |  |  | \(.sources | map(.arrived) | add) | \((.sources | map(.arrived_per_day) | add) | round2) | \(.sources | map(.closed_by_pr) | add) | \(.sources | map(.done_no_pr) | add) | \(.sources | map(.dropped) | add) | \(.sources | map(.dup) | add) | \(.sources | map(.gone) | add) | \(.sources | map(.still_open) | add) |" end
  '
}

# board [--json] [--vs FILE] [--oldest N] -- the board-cleanup report (that skill's steps 2 and 9): per board,
# its open agent-lane rows by category (priority, doing with no live queue item, untriaged, no detail line, no
# brief, no points, no epic, older than 14 and 30 days, notes doctor findings), the fleet lines room and chain
# own (read from them, never counted here), and the oldest rows left; --vs reads an earlier --json and prints
# before against after.
cmd_board() {
  local json=0 vs='' oldest=$BOARD_OLDEST args=("$@") usage="usage: fleet-bench board [--json] [--vs FILE] [--oldest N]"
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1 ;;
      --vs) [ -n "${2:-}" ] || { say "$usage"; return 2; }; vs=$2; shift ;;
      --oldest) oldest=${2:-}; shift ;;
      *) say "$usage"; return 2 ;;
    esac
    shift
  done
  case "$oldest" in ""|*[!0-9]*) say "board: --oldest is a whole number of rows"; return 2 ;; esac
  [ -z "$vs" ] || [ "$json" = 0 ] || { say "board: --vs prints the table; save a --json read without it"; return 2; }
  [ -z "$vs" ] || jq -e '.boards | arrays' "$vs" >/dev/null 2>&1 || { say "board: $vs is not a fleet-bench board --json"; return 2; }
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_board "${args[@]}"; return; }
  local c=$BENCH_READ_CACHE n d k room chain='{}' now_json
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)' > "$c/board.feed" && [ -s "$c/board.feed" ] \
    || { say "board: the board feed cannot be read"; return 1; }
  # a queue that cannot be read leaves stale doing unknown (null), never every doing row stale
  bench_read $BENCH_ITEMS_CMD 2>/dev/null | jq -cs 'map(.row // empty)' > "$c/board.items" 2>/dev/null || echo null > "$c/board.items"
  # one `<profile>/<project>: <finding>` line each; no lines read as null, not as a clean board
  { bench_read $BENCH_DOCTOR_PROJECTS_CMD 2>/dev/null || :; } | jq -Rcs 'split("\n") | map(capture("^(?<k>[^/: ]+/[^: ]+): ") | .k)
    | if length == 0 then null else group_by(.) | map({key: .[0], value: length}) | from_entries end' > "$c/board.doctor"
  read -r n d < <(board_reading)
  room=$(intake_room)
  for k in urgent_per_board stale_urgent_d; do
    chain=$(cmd_chain --kpi "$k" --json 2>/dev/null | jq -c --argjson a "$chain" --arg k "$k" '$a + {($k): {value: .[$k]["7d"], max: .[$k].threshold}}' 2>/dev/null) \
      || chain=$(jq -cn --argjson a "${chain:-{\}}" --arg k "$k" '$a + {($k): {value: null, max: null}}')
  done
  now_json=$(jq -n --argjson t "$(now)" --argjson oldest "$oldest" --arg n "$n" --arg d "$d" --arg room "$room" --argjson chain "$chain" \
    --slurpfile f "$c/board.feed" --slurpfile i "$c/board.items" --slurpfile dr "$c/board.doctor" "$JQ_LIB"'
    def num: tonumber? // null;
    def age($t): if (.since // "" | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}$")) then (($t - (.since + "T12:00:00Z" | fromdateiso8601)) / 86400 | floor) else null end;
    def brief: (.details // []) as $x | ($x | any(test("^goal:"))) and ($x | any(test("^check:")));
    def count(f): map(select(f)) | length;
    ($i[0]) as $items | ($dr[0]) as $doc
    | (if $items == null then null else $items | map({key: ., value: true}) | from_entries end) as $live
    | def counts: {
        rows: length,
        doing: count(.state == "doing"),
        doing_stale: (if $live == null then null else count(.state == "doing" and ($live[.project + ":" + .id] | not)) end),
        urgent: count(.priority == "urgent"), high: count(.priority == "high"), normal: count(.priority == "normal"), low: count(.priority == "low"),
        untriaged: count(.untriaged == true),
        no_detail: count((.details // []) | length == 0),
        no_brief: count(brief | not),
        no_points: count(.points == null),
        no_epic: count((.parent // "") == ""),
        over_14d: count((age($t) // 0) > 14),
        over_30d: count((age($t) // 0) > 30)};
      [$f[0].rows[] | select(.lane == "agent" and (.state == "open" or .state == "doing") and .automation != false)] as $rows
    | ($rows | group_by([.profile, .project]) | map(
        (.[0].profile + "/" + .[0].project) as $b
        | {board: $b} + counts + {doctor: (if $doc == null then null else $doc[$b] // 0 end),
           oldest: (map(select(age($t) != null)) | sort_by(.since, .id) | .[:$oldest] | map({id, age_d: age($t), text: (.text // "" | gsub(" #[^ ]+"; "") | .[:90])}))})
      | sort_by(-.rows, .board)) as $boards
    | {date: ($t | strflocaltime("%Y-%m-%d")),
       room: {board_open: ($n | num), board_days: ($d | num), line: $room},
       chain: $chain,
       queue_active: (if $items == null then null else $items | length end),
       doctor: (if $doc == null then null else [$doc[]] | add // 0 end),
       total: ($rows | counts),
       boards: $boards}') || { say "board: the count failed"; return 1; }
  if [ "$json" = 1 ]; then printf '%s\n' "$now_json"; return 0; fi
  if [ -n "$vs" ]; then
    jq -rn --slurpfile b "$vs" --argjson a "$now_json" '
      def d: if . == null then "?" else tostring end;
      $b[0] as $b
      | ["board_open", "board_days", "urgent_per_board", "stale_urgent_d", "doctor", "rows", "doing", "doing_stale", "urgent", "high", "normal", "low",
         "untriaged", "no_detail", "no_brief", "no_points", "no_epic", "over_14d", "over_30d"] as $keys
      | def pick($k): if $k == "board_open" or $k == "board_days" then .room[$k] elif $k == "urgent_per_board" or $k == "stale_urgent_d" then .chain[$k].value
          elif $k == "doctor" then .doctor else .total[$k] end;
      "board: \($b.date) against \($a.date)",
      "| metric | before | after |", "|---|---|---|",
      ($keys[] as $k | "| \($k) | \($b | pick($k) | d) | \($a | pick($k) | d) |"),
      "",
      "| board | rows before | rows after |", "|---|---|---|",
      (([$b.boards[].board, $a.boards[].board] | unique)[] as $x
        | "| \($x) | \([$b.boards[] | select(.board == $x) | .rows][0] // 0) | \([$a.boards[] | select(.board == $x) | .rows][0] // 0) |")'
    return 0
  fi
  jq -r --argjson oldest "$oldest" '
    def d: if . == null then "?" else tostring end;
    def cells: "\(.rows) | \(.doing) | \(.doing_stale | d) | \(.urgent) | \(.high) | \(.normal) | \(.low) | \(.untriaged) | \(.no_detail) | \(.no_brief) | \(.no_points) | \(.no_epic) | \(.over_14d) | \(.over_30d)";
    "board \(.date): \(.total.rows) open agent rows on \(.boards | length) boards",
    .room.line,
    "chain: urgent_per_board \(.chain.urgent_per_board.value | d) (max \(.chain.urgent_per_board.max | d)), stale_urgent_d \(.chain.stale_urgent_d.value | d) (max \(.chain.stale_urgent_d.max | d))",
    "queue: \(.queue_active | d) active items; doctor: \(.doctor | d) findings (notes doctor --projects)",
    "",
    "| board | rows | doing | stale doing | urgent | high | normal | low | untriaged | no detail | no brief | no points | no epic | >14d | >30d | doctor |",
    "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|",
    (.boards[] | "| \(.board) | \(cells) | \(.doctor | d) |"),
    "| total | \(.total | cells) | \(.doctor | d) |",
    (if $oldest > 0 then "", "Left, the \($oldest) oldest rows per board:", (.boards[] | select(.oldest | length > 0) | "\(.board)", (.oldest[] | "  \(.id)  \(.age_d)d  \(.text)")) else empty end)
  ' <<<"$now_json"
}

# churn_rows -> churn_rows of CHURN_JQ over the agent-runtime ingest events and the dotfiles merge dates; a failure when the ingest
# record cannot be read. A merge log that cannot be read or lists no merge leaves the merge-based KPIs null (merges_known false), never 0.
churn_rows() {
  local m merges=null c cap=null
  [ -r "$BENCH_INGEST" ] || return 1
  # The cap's day counts are notes' (one reader of the predicate); a notes that cannot give them leaves the two KPIs null, never 0.
  if c=$($BENCH_INTAKE_CMD 2>/dev/null); then
    cap=$(jq -sc 'map(select(type == "object" and .project == "agent-runtime")) | if length == 0 then null else (map({key: .date, value: {admitted, refused}}) | from_entries) end' <<<"$c" 2>/dev/null) || cap=null
    [ -n "$cap" ] || cap=null
  fi
  if m=$($BENCH_CHURN_MERGES_CMD 2>/dev/null); then
    merges=$(jq -Rsc 'split("\n") | map(select(test("^[0-9]{4}-[0-9]{2}-[0-9]{2}$"))) | if length == 0 then null else . end' <<<"$m") || merges=null
  fi
  inflow_events agent-runtime | jq -sc --argjson m "$merges" --argjson cap "$cap" "$JQ_LIB$CHURN_JQ"'churn_rows($m; $cap)'
}

# churn_kpi <now> -> the churn KPI object, the same shape as comms_kpi; {} when the ingest record cannot be read
churn_kpi() {
  local ch
  ch=$(churn_rows) || { echo '{}'; return 0; }
  jq -nc --argjson t "$1" --argjson ch "$ch" "$JQ_LIB$CHURN_JQ"'
    churn_kpis($ch; $t; 7) as $a | churn_kpis($ch; $t; 28) as $b | $a | with_entries(.value = {"7d": .value, "28d": $b[.key]})'
}

# churn [--days N] [--json|--check] -- agent-runtime's churn a local day, oldest first: N complete days and today so far.
# --check prints nothing when it holds; when filed exceeded closed on each of the last CHURN_RUN_DAYS complete days it prints those days and exits 1.
cmd_churn() {
  local days=7 json=0 check=0 ch rows
  while [ $# -gt 0 ]; do
    case "$1" in
      --days) days=${2:?--days needs a number}; shift ;;
      --json) json=1 ;;
      --check) check=1 ;;
      *) say "usage: fleet-bench churn [--days N] [--json|--check]"; return 2 ;;
    esac
    shift
  done
  case "$days" in ""|*[!0-9]*|0) say "churn: --days is a whole number of days"; return 2 ;; esac
  [ "$check" = 0 ] || [ "$days" -ge "$CHURN_RUN_DAYS" ] || days=$CHURN_RUN_DAYS
  ch=$(churn_rows) || { say "churn: the ingest record cannot be read ($BENCH_INGEST)"; [ "$check" = 0 ] && return 1; return 2; }
  rows=$(jq -nc --argjson t "$(now)" --argjson n "$days" --argjson ch "$ch" '
    ($t | strflocaltime("%Y-%m-%d")) as $today
    | [range($n; -1; -1) | ($t | strflocaltime("%Y-%m-%d") + "T12:00:00Z" | fromdateiso8601) - . * 86400 | strftime("%Y-%m-%d")]
    | map(. as $d | ($ch.days[$d] // {}) as $r
        | {date: $d, complete: ($d != $today), merges: (if $ch.merges_known then ($r.merges // 0) else null end),
           filed: ($r.filed // 0), closed: ($r.closed // 0), dropped: ($r.dropped // 0), reopened: ($r.reopened // 0), followups: ($r.followups // 0),
           admitted: (if $ch.cap_known then ($r.admitted // 0) else null end), refused: (if $ch.cap_known then ($r.refused // 0) else null end)})') || return 1
  if [ "$check" = 1 ]; then
    # nothing when it holds, the days that tripped it when it does; fewer complete days than CHURN_RUN_DAYS is no trip
    jq -e --argjson k "$CHURN_RUN_DAYS" '[.[] | select(.complete)] | .[-$k:] | (length < $k or any(.filed <= .closed))' <<<"$rows" >/dev/null && return 0
    jq -r --argjson k "$CHURN_RUN_DAYS" '[.[] | select(.complete)] | .[-$k:][] | "churn \(.date): filed \(.filed), closed \(.closed)"' <<<"$rows"
    echo "churn: filed exceeded closed $CHURN_RUN_DAYS days running"
    return 1
  fi
  if [ "$json" = 1 ]; then jq -c '.[]' <<<"$rows"; return 0; fi
  jq -r '"| date | merges | filed | closed | dropped | reopened | followups | admitted | refused |", "|---|---|---|---|---|---|---|---|---|",
    (.[] | "| \(.date)\(if .complete then "" else " (so far)" end) | \(.merges // "-") | \(.filed) | \(.closed) | \(.dropped) | \(.reopened) | \(.followups) | \(.admitted // "-") | \(.refused // "-") |")' <<<"$rows"
}

# startup [--json|--check] -- Claude Code start times over the last startup_rolling_n (20) starts:
# the medians of ready, process (harness boot) and hook ms, each hook phase and each MCP server's
# spawn. The threshold and window are kpi-thresholds keys, the same startup_ready_ms_p50_max the KPI
# table uses. --check is the claude-startup watch's probe: exit 1 past the threshold, 2 when no
# SessionStart row (a resume counts) is newer than startup_stale_h (48) or the newest start has no
# ready time: a quiet or blind recorder trips too.
cmd_startup() {
  local lim='{}' json
  case "${1:-}" in ""|--json|--check) ;; *) say "usage: fleet-bench startup [--json|--check]"; return 2 ;; esac
  [ -r "$KPI_THRESHOLDS" ] && lim=$(kpi_lines | kv_json)
  json=$(jq -nc --argjson t "$(now)" --argjson lim "$lim" --slurpfile r <(startup_rows) "$JQ_LIB$STARTUP_JQ"'
    def p50(f): map(f | numbers) | median | if . == null then null else round end;
    def p50by(s): [s] | group_by(.key) | map({key: .[0].key, value: p50(.value)}) | from_entries;
    ($lim.startup_rolling_n // 20) as $n | ($lim.startup_stale_h // 48) as $stale
    | ($r | starts | .[-$n:]) as $w | $lim.startup_ready_ms_p50_max as $max
    | ($w | p50(.ready_ms)) as $ready | ($r | last | .epoch) as $newest
    | {starts: ($w | length), newest_epoch: $newest, ready_ms_p50: $ready,
       process_ms_p50: ($w | p50(.process_ms)), hook_ms_p50: ($w | p50(.hook_ms)),
       phases_p50: p50by($w[] | .hooks[]? | .name as $h | .phases // {} | to_entries[] | {key: "\($h).\(.key)", value}),
       mcp_spawn_ms_p50: p50by($w[] | .mcp[]? | {key: .name, value: .spawn_ms}),
       threshold: $max, window: $n, stale_h: $stale,
       status: (if $newest == null or $newest < $t - $stale * 3600 then "stale"
                elif ([$r[] | select(.source == "startup")] | last | .ready_ms | type) != "number" then "blind"
                elif $max != null and $ready > $max then "past" else "ok" end)}') || return 1
  [ "${1:-}" = --json ] && { printf '%s\n' "$json"; return 0; }
  jq -r "$JQ_LIB"'
    def s: if . == null then "-" else "\(. / 1000 | round2)s" end;
    if .status == "stale" then
      if .newest_epoch == null then "startup: no Claude Code start recorded, is startup-telemetry.sh deployed?"
      else "startup: no Claude Code start recorded in \(.stale_h)h (newest \(.newest_epoch | todate))" end
    elif .status == "blind" then "startup: rows are written but the newest start has no ready time: is its claude process found?"
    else "startup: ready p50 \(.ready_ms_p50 | s) over the last \(.starts) starts"
         + (if .threshold == null then ", no startup_ready_ms_p50_max"
            elif .status == "past" then ", past startup_ready_ms_p50_max \(.threshold | s)"
            else " (max \(.threshold | s))" end)
         + ": process \(.process_ms_p50 | s), hooks \(.hook_ms_p50 | s)"
         + ([.phases_p50 | to_entries | sort_by(-.value) | .[:3][] | "\(.key) \(.value | s)"]
            | if length > 0 then " (" + join(", ") + ")" else "" end)
         + ([.mcp_spawn_ms_p50 | to_entries[] | "\(.key) \(.value | s)"]
            | if length > 0 then ", mcp spawn " + join(", ") else "" end)
    end' <<<"$json"
  [ "${1:-}" = --check ] || return 0
  case "$(jq -r .status <<<"$json")" in ok) return 0 ;; past) return 1 ;; *) return 2 ;; esac
}

# effect <T | owner/repo#N> [--days N] [--compare C] [--json] -- what changed after a change landed:
# each windowed KPI over the N days (BENCH_EFFECT_DAYS, 14) up to T against the N days after it. A
# PR is read as its merge time. Verdict per KPI: improved or regressed when it moved more than
# BENCH_EFFECT_FLAT (10%) the way better says, flat inside that, pending until the after window has
# ended, - when either side has no value. control is the same split at C, a time with no such
# change (default T - N days, the drift just before it), and net is the verdict unless control
# moved the same way, when it reads "as control": the KPI was moving anyway. A rework KPI reads
# each side lag days later (KPI_DEFS), so it is pending that much longer. Many changes land in any
# window, so even net is a lead to look at, never proof one change did it.
cmd_effect() {
  local ref='' days="$BENCH_EFFECT_DAYS" json=0 t info compare='' c
  local use="usage: fleet-bench effect <T | owner/repo#N> [--days N] [--compare C] [--json]"
  while [ $# -gt 0 ]; do
    case "$1" in
      --days) days="${2:?--days needs a count}"; shift ;;
      --compare) compare="${2:?--compare needs a time}"; shift ;;
      --json) json=1 ;;
      -*) say "$use"; return 2 ;;
      *) ref="$1" ;;
    esac
    shift
  done
  [ -n "$ref" ] || { say "$use"; return 2; }
  [[ "$days" =~ ^[1-9][0-9]*$ ]] || { say "effect: --days takes a day count"; return 2; }
  if [[ "$ref" == */*#* ]]; then
    # shellcheck source=/dev/null
    declare -F so_pr_view >/dev/null || . "$BENCH_SO_LIB" || return 1
    info=$(so_pr_view "$ref" "$(so_pr_dir "$ref")" mergedAt '.mergedAt // ""' 2>/dev/null) ||
      { say "effect: cannot read $ref from its forge"; return 1; }
    [ -n "$info" ] || { say "effect: $ref is not merged"; return 1; }
    t=$(date -d "$info" +%s)
  elif [[ "$ref" =~ ^[0-9]{1,9}$ ]]; then
    say "effect: $ref reads as a PR number; give it as owner/repo#$ref"; return 2
  else
    t=$(throughput_epoch "$ref") || { say "effect: cannot read the time $ref"; return 2; }
  fi
  local cmp out
  cmp=$(throughput_epoch "${compare:-$((t - days * 86400))}") || { say "effect: cannot read the compare time ${compare:-T - $days days}"; return 2; }
  # a control split within N days of T would hold the change it is the control for
  [ $(( cmp > t ? cmp - t : t - cmp )) -ge $((days * 86400)) ] || { say "effect: --compare must be $days days or more from the change"; return 2; }
  out=$(jq -n --argjson t "$t" --argjson cmp "$cmp" --argjson d "$days" --argjson now "$(now)" --argjson flat "$BENCH_EFFECT_FLAT" \
        --arg ref "$ref" --slurpfile o <(outcomes_newest) --slurpfile c <(ci_claimed) --slurpfile k "$(kpi_canary)" --slurpfile tk <(kpi_tokens) "$KPI_DEFS"'
    bots as $bot
    # one change point: {x, b, a}, its time and the windows either side of it, each read once
    | def point($x): {x: $x, b: win($x; $d), a: win($x + $d * 86400; $d)};
    # a rework KPI reads its cohort lag days later, so it is pending that much longer
    def split($p; $k; $dir): (rework_kpi[$k].lag // 0) as $l | ($now >= $p.x + ($d + $l) * 86400) as $done
      | (if $l > 0 then [reworked($bot; $p.x + $l * 86400; $d; $k), reworked($bot; $p.x + ($d + $l) * 86400; $d; $k)]
         else [$p.b[$k], $p.a[$k]] end) as [$b, $a]
      | {before: $b, after: (if $done then $a else null end),
         verdict: (if ($done | not) then "pending" else move($b; $a; $dir; $flat) end)};
    point($t) as $pt | point($cmp) as $pc
    | {ref: $ref, at: ($t | todate), days: $d, compare: ($cmp | todate),
       kpis: [$pt.b | keys_unsorted[] as $k | better[$k] as $dir | split($pt; $k; $dir) as $x | split($pc; $k; $dir).verdict as $ctl
         | {kpi: $k, before: $x.before, after: $x.after, verdict: $x.verdict, control: $ctl,
            net: (if ($x.verdict | IN("improved", "regressed")) and $x.verdict == $ctl then "as control" else $x.verdict end)}]}') || return 1
  if [ "$json" = 1 ]; then jq -c . <<<"$out"; return 0; fi
  jq -r '"effect of \(.ref) at \(.at), \(.days)d before vs after; control: the same split at \(.compare):",
    "| KPI | before | after | verdict | control | net |", "|---|---|---|---|---|---|",
    (.kpis[] | "| \(.kpi) | \(.before // "-") | \(.after // "-") | \(.verdict) | \(.control) | \(.net) |")' <<<"$out"
}
