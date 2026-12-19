# shellcheck shell=bash
# fleet-bench lib/kpi.sh: KPI values and their breakdowns: the kpi, queue, requests, inflow, churn, startup, effect, models, skills, landed, sources and sizes subcommands.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# kpi_live <now> -> the comms, judge, ask, startup, sandbox, pool, close-to-start, churn, owners and parity KPIs as one
# object (store kpi-live, src/bench/live.rs, says what each is). comms and judge are their snapshot's KPI
# object, none when there is none or it is stale, so both KPIs show - rather than an old number. owners is
# `fact-owners count --json`'s {owner_debt, unowned}, counted there and never here, read as now rows. An
# agent-ask that cannot be read gives no ask KPIs. Every read runs at once (par_go).
kpi_live() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads kpi_live "$@"; return; }
  local PAR PAR_PIDS no
  par_open || return 1
  par_go asks no_stderr $BENCH_ASKS_ALL_CMD
  par_go comms no_stderr $BENCH_COMMS_CMD kpi --json
  par_go judge no_stderr $BENCH_JUDGE_CMD kpi --json
  par_go owners no_stderr timeout 60 $BENCH_OWNERS_CMD count --json
  par_go parity parity_kpi "$1"
  par_go pool pool_reads "$1"
  par_go close close_start_kpi "$1"
  churn_go
  par_wait
  mapfile -t no < <(par_failed asks merges)
  bench_store kpi-live --at "$1" "${no[@]}" --ingest "$(ingest_path)" --merges "$PAR/merges" \
    --asks "$PAR/asks" --comms "$PAR/comms" --judge "$PAR/judge" --owners "$PAR/owners" --parity "$PAR/parity" \
    --starts "$CLAUDE_STARTUP_LOG" --calls "$BENCH_CALLS" --pool "$PAR/pool" --close "$PAR/close"
}

# no_stderr <cmd>... -> cmd with its stderr dropped: a reader whose failure the store op reports itself.
no_stderr() { "$@" 2>/dev/null; }

# pool_reads <now> -> what pool_busy_share is read from: the time average of cc:pool_busy over
# cc:pool_slots, summed over the pools fleet-dispatch's idle-pool rank term watches (BENCH_CLASSES
# `idle_pool.pools`), sampled every 10m, over 7d then 28d, one VictoriaMetrics answer a line ({} for
# one unread: a replay has no range answer); nothing with no knob. Read from VictoriaMetrics (vm_map):
# Prometheus keeps about 52 h, so both windows read from it were the same 2-day number.
pool_reads() {
  local re q w d
  re=$(prom_label_re "$(jq -c '.idle_pool.pools' "$BENCH_CLASSES" 2>/dev/null)")
  [ -n "$re" ] || return 0
  q="(sum(cc:pool_busy{pool=~\"$re\"}) / sum(cc:pool_slots{pool=~\"$re\"}))"
  for d in 7d 28d; do
    w=$(vm_map - "avg_over_time(${q}[$d:10m])" "$1") && [ -n "$w" ] || w='{}'
    printf '%s\n' "$w"
  done
}

# churn_go -> starts the churn inputs' section (store churn, src/bench/churn.rs): merges, the dotfiles
# merge dates; the chain events are read by the binary (src/bench/events.rs). par_failed marks a read
# that failed, so its KPIs read null, never 0.
churn_go() {
  par_go merges no_stderr $BENCH_CHURN_MERGES_CMD
}

# churn_reads <cmd> <arg>... -> cmd with the churn inputs added.
churn_reads() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads churn_reads "$@"; return; }
  local PAR PAR_PIDS no
  par_open || return 1
  churn_go
  par_wait
  mapfile -t no < <(par_failed merges)
  "$@" "${no[@]}" --ingest "$(ingest_path)" --merges "$PAR/merges"
}

# close_start_kpi <now> -> {close_to_start_p90_s: {"7d", "28d", n, unserved}}: p90 seconds from a close that left a start
# owed to the next start (ar-8065, epic ar-4935). A close is a done item, not a job, whose run (started to
# finished) passed 2 min. It owes a start when a room line (BENCH_ROOM_LOG, fleet-dispatch room_record) within
# BENCH_CLOSE_LOOK_S after it shows a runnable item and room to start it (free units under the target); one line
# owes at most min(runnable, room) closes, the earliest. The gap runs from when the room opened: the latest of the
# close, the room line before that one (it showed none) and the wake that line's kick served. Closes take
# starts one each, in order (a start is any item's started or first_started); a close no start serves before a
# later line shows no room or no work is counted to that line, else to now; unserved counts the closes of the
# 7d window that ended that way, at a line and not at a start (ar-9918). A line whose room is null (a serve read
# beside its round's launches, which took all its room: pass_room) is no read of the room, so it ends no close and
# owes none: the starts it left to land are the ones the earlier line owed. The log is the lease holder's, so
# the KPI covers its tenure: lines and closes from before it began are a past tenure's, whose last line may still
# owe a start the next holder made elsewhere (the 2026-12-15 razer -> cachyos handoff, ar-9899). 28d reads null
# while the tenure is shorter, never the tenure's p90 again (ar-10435); 7d, the bar's reading, counts the tenure's
# closes, so a handoff never blinds the bar for a week; {} when the log or the queue is unreadable, or off the
# holder (close_tenure).
close_start_kpi() {
  local since done act ten
  [ -s "$BENCH_ROOM_LOG" ] && ten=$(close_tenure) || { echo '{}'; return 0; }
  since=$(( $1 - 28 * 86400 ))
  [ -n "$ten" ] && [ "$ten" -gt "$since" ] && since=$ten
  done=$(bench_read $BENCH_DONE_ITEMS_CMD --keys "$DONE_KEYS_CLOSE" --since "$(date -d "@$(( since - 86400 ))" +%F)" 2>/dev/null) || { echo '{}'; return 0; }
  act=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) || { echo '{}'; return 0; }
  # bounded: t, s, ten and look are numbers; the items go by --slurpfile
  jq -nc --argjson t "$1" --argjson s "$since" --argjson ten "${ten:-null}" --argjson look "$BENCH_CLOSE_LOOK_S" --slurpfile rl "$BENCH_ROOM_LOG" \
     --slurpfile d <(printf '%s\n' "$done") --slurpfile a <(printf '%s\n' "$act") "$JQ_LIB"'
    def lb($x): . as $v | [0, length] | until(.[0] >= .[1]; ((.[0] + .[1]) / 2 | floor) as $m
      | if $v[$m] < $x then [$m + 1, .[1]] else [.[0], $m] end) | .[0];
    def owed: [.r, .m] | min;
    def open: owed > 0;
    [$rl[] | objects | {e: (.ts | epoch), r: (.runnable // 0), m: .room, w: .wake}
     | select(.e != null and .e >= $s and .e <= $t and (.m | numbers))] | sort_by(.e) as $rm
    | ($rm | map(.e)) as $re | ($rm | length) as $n
    | [$d[], $a[] | select((.mode // "") != "job") | {slug, e: (.started, .first_started | epoch | numbers)} | select(.e <= $t)]
      | unique | map(.e) | sort as $st
    | [$d[] | select((.mode // "") != "job") | {f: (.finished | epoch), b: (.started | epoch)}
       | select(.f != null and .b != null and .f > $s and .f <= $t and .f - .b > 120) | .f] | sort
    | map(. as $f | ($re | lb($f)) as $i
          | first(range($i; $n) | select($re[.] <= $f + $look and ($rm[.] | open))) as $j
          | {f: $f, j: $j, t0: ([$f, (if $j > $i then $re[$j - 1] else $f end), ($rm[$j].w | numbers // $f)] | max)})
    | group_by(.j) | map(sort_by(.t0) | .[:($rm[.[0].j] | owed)]) | add // [] | sort_by(.t0)
    | reduce .[] as $c ({p: 0, out: []};
        (first(range($c.j + 1; $n) | select($rm[.] | open | not) | $re[.]) // $t) as $end
        | ([($st | lb($c.t0)), .p] | max) as $k
        | if $k < ($st | length) and $st[$k] <= $end then .p = $k + 1 | .out += [{f: $c.f, gap: ($st[$k] - $c.t0)}]
          else .out += [{f: $c.f, gap: ($end - $c.t0), u: ($end < $t)}] end)
    | .out as $g
    | def w($x): [$g[] | select(.f > $t - $x * 86400)];
      w(7) as $a | {close_to_start_p90_s: {"7d": ($a | map(.gap) | p90), "28d": (if ($ten // 0) > $t - 28 * 86400 then null else w(28) | map(.gap) | p90 end), n: ($a | length), unserved: ($a | map(select(.u)) | length)}}' 2>/dev/null || echo '{}'
}

# close_tenure -- rc 0 when this machine's BENCH_ROOM_LOG is the one close_to_start_p90_s counts: it holds the
# fleet lease, or no holder is known (fleet-lease tenure exits 0 or 2, as held does for fleet-hosts.sh
# fleet_lease_here), and on the holder prints the epoch its tenure began (nothing when unread). Off the holder the
# log is this machine's last tenure's, or none, and a worker cannot reach the holder's over ssh (hp-victus holds no
# login there, ar-9136), so kpi --check says unreadable (close_unreadable) and never reads a stale or empty log as clear.
close_tenure() {
  local rc=0 t
  t=$("${FLEET_LEASE:-fleet-lease}" tenure 2>/dev/null) || rc=$?
  [ "$rc" != 1 ] || return 1
  [[ "$t" =~ ^[0-9]+$ ]] && echo "$t"
  return 0
}

# close_unreadable <kpi json> -- an `unreadable:` line and rc 2 when <kpi json> holds close_to_start_p90_s and this
# machine cannot count it (close_tenure); rc 0 otherwise.
close_unreadable() {
  jq -e --arg k "$KPI_CLOSE" 'has($k)' <<<"$1" >/dev/null 2>&1 || return 0
  close_tenure >/dev/null && return 0
  local h; h=$("${FLEET_LEASE:-fleet-lease}" holder 2>/dev/null) || h=''
  echo "unreadable: $KPI_CLOSE counts the room log the fleet lease holder's passes write, and this machine does not hold the lease; run the check on ${h:-the holder (fleet-lease status)}"
  return 2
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
# other than the default profile (claude) with a done item in either window, 7d the models window (models_json's done non-canary
# items) and 28d the same report over 28 days: its non-landing share, the done items that did not land (no PR, failed, a limit
# or other unrated end) over all of them, less claude's own share over that window, so a check or doc item that opens no PR
# weighs the same on both sides. A window with under parity_min_n (kpi-thresholds, 10) done items of the pair has a null gap,
# never a rate on a handful. n, bad_rate and claude_rate are the 7d window's. `parity_bad_gap_max` bounds every one (ar-5362).
# The same object carries unrecorded_model_share {7d, 28d, n}: the `unrecorded` pairing's done and returned items over
# every pairing's in each window, held by `unrecorded_model_share_max` (ar-10437).
parity_kpi() {
  local min=10
  run_types_ok || { echo '{}'; return 0; }
  [ -r "$KPI_THRESHOLDS" ] && min=$(kpi_lines | sed -n 's/^parity_min_n=\([0-9][0-9]*\)$/\1/p' | tail -1)
  models_json "$1" "" 2>/dev/null | bench_store parity-kpi --min "${min:-10}" --run-types "$DISPATCH_RUN_TYPES" --wide <(BENCH_QUEUE_DAYS=28 models_json "$1" "" 2>/dev/null) || echo '{}'
}


# kpi_store <op> <flag>... -> the store kpi op over the outcome, CI, canary and token rows it reads.
kpi_store() { bench_store "$@" --outcomes <(outcomes_newest) --ci <(ci_claimed) --canary "$(kpi_canary)" --tokens <(kpi_tokens); }

# kpi_json <now> <ledger counts> [live] -> one object keyed by KPI, in table order. live is
# kpi_live's object, read now when not given. kpi --at gives {} and no counts, so the comms and the
# counted-now KPIs read null: nothing records them as of a past time. chain gives {}: it keeps only
# counted-now rows.
kpi_json() {
  local cm=${3:-}
  [ -n "$cm" ] || cm=$(kpi_live "$1")
  kpi_store kpi-json --at "$1" \
    --counts <(kv_json <<<"$2") --limits <(kpi_limits) --live <(printf '%s\n' "$cm") --counted-keys "$KPI_NOW" \
    --live-keys "$KPI_COMMS $KPI_JUDGE $KPI_ASKS $KPI_STARTUP $KPI_SANDBOX $KPI_POOL $KPI_CLOSE unrecorded_model_share $KPI_CHURN" --owner-keys "$KPI_OWNERS"
}

# kpi_trend <now> <days> -> one object a day, oldest first: {date, <kpi>: its 7d value as of that
# day's end}. The outcome rows are the history, so a trend needs no store of its own.
kpi_trend() { churn_reads kpi_store kpi-trend --at "$1" --days "$2"; }

# kpi_table <kpi json> -> the markdown table kpi prints and the scorecard carries
kpi_table() { bench_store kpi-table --days "$BENCH_QUEUE_DAYS" <<<"$1"; }

# vitals_json <kpi json> -> the BENCH_VITALS rows in their order, each with the question it answers. A key
# kpi_json does not carry stays as a row with no value: a dropped row reads as a healthy one.
vitals_json() {
  local vit
  vit=$(bench_store vitals --spec "$BENCH_VITALS") || return 1
  # bounded: one {question, kpi} per BENCH_VITALS word, a handful of conf names
  jq -c --argjson vit "$vit" '. as $k | [$vit[] | {"7d": null, "28d": null, threshold: null, bound: null, status: "-", now: false} + ($k[.kpi] // {}) + .]' <<<"$1"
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
  $BENCH_QUEUE_STATS_CMD --since "$since" 2>/dev/null | bench_store queue-stats 2>/dev/null
}

cmd_queue() {
  local s
  case "${1:-}" in ""|--json) ;; *) say "usage: fleet-bench queue [--json]"; return 2 ;; esac
  s=$(queue_stats "$(now)") || { say "agent-queue stats unreadable"; return 1; }
  if [ "${1:-}" = --json ]; then printf '%s\n' "$s"; else bench_store queue-line --days "$BENCH_QUEUE_DAYS" <<<"$s"; fi
}

# cmd_requests [--json] [--since T]: the human's requests, from the queue, the fleet state document
# and the ETAs. T defaults to the last rundown, so a finished request is told once. Rust shapes
# them (store requests: bench/requests.rs); this gathers.
cmd_requests() {
  local json=0 since='' t items first done_items etas last state=() as=()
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
  first=$(bench_store requests-first --since "$since" <<<"$items") || return 1
  done_items=$(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$first" +%F)") || { say "the agent queue's done items are unreadable"; return 1; }
  [ -r "$STATE_FILE" ] && state=(--state "$STATE_FILE")
  [ "$json" = 1 ] && as=(--json)
  etas=$(live_now | bench_store eta --cells)
  bench_store requests --items <(printf '%s\n%s\n' "$items" "$done_items") --etas <(printf '%s\n' "$etas") \
    --since "$since" "${state[@]}" "${as[@]}"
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
  bench_store queue-section --days "$BENCH_QUEUE_DAYS" <<<"$s" || echo "- queue ${BENCH_QUEUE_DAYS}d: ? (\`agent-queue stats\` has a table that does not read)"
}

# models_json <now> [by]: per model and run type (run_type: lib/run-types.sh run_type_jq, the run-type profile of the item's agent; the default when unset, unprofiled for a harness no profile takes), the queue items
# finished in the last BENCH_QUEUE_DAYS days (the model= fleet-dispatch stamped at start) joined to
# their sessions' outcomes (cost_usd, escaped PRs), and model-lane's runs in the same days by the model
# and run type of the harness they ran on (redo). Each item's verdict is the outcome agent-queue stamped on it at close
# (fleet src/queue/outcome.rs: landed, no-pr, unrated, failed, cancelled); a cancel counts against no pairing.
# An item started before fleet-dispatch stamped model= takes the model its sessions spent most on
# (cost_by_model), or with no cost the one their rows name most (models), as the alias an item names
# (claude-opus-5-5 is opus); unrecorded is an item none of whose sessions has an outcomes row. A hand session's
# add --running or own claim stamps model= from its transcript (agent-queue store session-model), as dispatch's start
# does. An item with no model= and no session ran on no model (returned before it started, dropped as done by another
# PR, worked by a script such as a merge train) and is in no row.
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
# models_items <now> <by> <run-type jq> -> the done items models_json reads, one line each, then {"ok": true} when the
# cut exited 0, so a cut that died fails the call; a queue read that failed is no items, as it was before the cut. Memory follows the window, not the stores (ar-9434): each item is
# cut to the fields models_json reads, its canary mode decided first (run_mode_is may read any field), and one older
# than the queue window counts only if landed (escaped); with role every item names its role to the runs of the
# window, so then all are kept. A field models_json starts to read on an item goes in this cut.
models_items() {
  local qday eday keep='finished_since($qs) or landed'
  qday=$(date -d "@$(( $1 - BENCH_QUEUE_DAYS * 86400 ))" +%F) eday=$(date -d "@$(( $1 - BENCH_ESCAPE_DAYS * 86400 ))" +%F)
  case ",$2," in *,role,*) keep=true ;; esac
  # bounded: an epoch second
  { bench_read $BENCH_DONE_ITEMS_CMD --keys "$DONE_KEYS_MODELS" --since "$([[ $qday < $eday ]] && echo "$qday" || echo "$eday")" 2>/dev/null || :; } \
    | jq -c --argjson qs "$(date -d "$qday" +%s)" "$JQ_LIB$3"'select('"$keep"') | {slug, model, harness, agent, outcome, end_reason, finished, sessions, lane_run, gateway_cost_usd, review_fix, pr, prs, canary: run_mode_is("canary")}' \
    && echo '{"ok":true}'
}

# models_json <now> [by]: the counting is the store op models-json (src/bench/models.rs, which also folds
# model-lane's run log as lib/lane-runs.jq does) over models_items' cut, the outcome rows, the run log and its
# voids, the pr-ci rows, the ci_moved map and source_attr's sessions.
models_json() {
  local since qday eday by="${2:-}" rt mv; since=$(( $1 - BENCH_QUEUE_DAYS * 86400 )) eday=$(date -d "@$(( $1 - BENCH_ESCAPE_DAYS * 86400 ))" +%F); qday=$(date -d "@$since" +%F); rt=$(run_type_jq) || return 1; mv=$(bench_read ci_moved) || mv='{}'
  bench_store models-json --now "$1" --days "$BENCH_QUEUE_DAYS" --escape-days "$BENCH_ESCAPE_DAYS" --qday "$(date -d "$qday" +%s)" --eday "$(date -d "$eday" +%s)" \
    --by "$by" --run-types "$DISPATCH_RUN_TYPES" --items <(models_items "$1" "$by" "$rt") --outcomes <(outcomes_latest) --moved "$mv" \
    --lane-log "$BENCH_LANE_LOG" --voids "$BENCH_LANE_VOIDS" --ci "$CI" --sessions <(source_attr "$1" | jq -c '.sessions')
}

# models_section <now> [by]: the models table, in the scorecard; by (a comma list) splits each pairing
# by class, the task class stamped on its sessions' outcome rows (kind/size, from the item's roadmap
# row), by role, the system of that row, and by lane, the model-lane lane its run logged under
models_section() {
  local j by="${2:-}" cols=""
  echo "## Models"
  echo
  echo "Queue items finished in the last ${BENCH_QUEUE_DAYS} days by the model and run type they started on (the run-type profile of the item's harness, \`fleet-dispatch profiles\`; unprofiled is a harness no profile takes), joined to their sessions' outcomes; redo is model-lane's runs on that pairing that were put back in the queue (\`model-lane report\`), less the runs \`model-lane void\` voided. Each item is counted by the \`outcome\` agent-queue stamped at its close: Landed is done ok with a PR; No PR is done ok with no PR on a kind whose exit is a PR; Unrated is an item whose verdict says nothing of the model (a check or doc kind that opened no PR, an end outside the model); Rate is Landed over Landed, No PR and Failed; Returned are items sent back to their board row to wait on an ask, a hold or a gate (cancelled, \`end_reason: returned\`): a workflow wait, in no Done, Rate or Failed. Source says what a cost is: list is an estimate at list price, not money paid; gateway is dollars metered at the LiteLLM gateway; mixed holds both. Per PR counts only PRs with a known cost. CI red is red CI runs per landed PR with a \`pr-ci\` row, first pass the share of those green first time. Points are percent points of the pairing's sources' weekly windows its landed items' sessions used (\`fleet-bench sources\`), per PR with a known share. Counts, not a winner: pairings ran different tasks."
  echo
  j=$(models_json "$1" "$by") || { echo "- models: ? (queue, outcomes or run-type profiles unreadable)"; return 0; }
  case ",$by," in *,class,*)
    echo "Class is kind/size of the item's roadmap row, stamped on its sessions' outcome rows by \`agentctl-session-outcomes\`; unclassed is an item none of whose sessions carries one (a row written before the stamp, or no row). Redo is model-lane's and has no class, so it is left out."
    echo
    cols="Class | " ;;
  esac
  case ",$by," in *,role,*)
    echo "Role is the system the item's board row is scoped to (\`fix(ci)\` is ci), stamped on its sessions' outcome rows by \`agentctl-session-outcomes\`, else the role \`model-lane log --role\` recorded on its run (a subagent's agent type, a runner's conf); _unscoped is an item with neither. Redo counts the runs of that role: a run of an item in the window takes the item's role, any other the role it logged."
    echo
    cols="${cols}Role | " ;;
  esac
  case ",$by," in *,lane,*)
    echo "Lane is the model-lane lane the item's run logged under (the run its \`lane_run=\` names); unrouted is an item that started with none."
    echo
    cols="${cols}Lane | " ;;
  esac
  echo "An item that ended for a cause outside the model (\`end_reason\` ${UNRATED_ENDS// /, }: a quota end, a provider failure, a kill) is Unrated: in Done, not in Rate or Failed. A canary item (\`from: canary\`) is an eval, not work: it is in the Canary column and in no other count of the row but Cost, so Done, Landed and Rate are real work only. First attempt is the share of items whose first rated run, on any pairing, was this one's and approved (a trainee diff the review rejected is a miss for its harness, and no first success for the Claude run that lands the row after); runs in lane eval are left out. Redo counts model-lane runs, not items, so a canary run outside lane eval still shows there. Cost and Points count only the sessions the pairing ran itself, never the Claude reviewer's or lander's, and Cost reads - when none of them has a price (agy publishes none)."
  echo
  echo "Rate and First pass show their Wilson 95% interval and n (rated items; PRs whose CI ran a gate), so a rate on a few items reads as the range it is; CI red is a mean count per PR, so it shows its n (PRs with a \`pr-ci\` row) and no interval."
  echo
  echo "Escaped per landed is the quality after merge, charged to the pairing that wrote the PR, over the landed items of the last ${BENCH_ESCAPE_DAYS} days: of those one of whose PRs a session-outcomes row read merged once its revert window had passed (n), the share with a PR later reverted, or rewritten by a fix that names it (session-outcomes' verified \`rework\`), with its Wilson 95% interval. It is a floor: a fix that names no PR, a revert pushed without a PR, or a repo with no clone is unseen, an item landed in the last week is not judged yet, and a fix named after the first week shows once session-outcomes re-reads the row at 30 days."
  echo
  local redo_h="Redo | " hdr
  case ",$by," in *,class,*) redo_h="" ;; esac
  hdr="${cols}Model | Run type | Done | Canary | Returned | Landed | No PR | Unrated | Rate | Failed | ${redo_h}First attempt | Escaped per landed | Cost | Per PR | Source | CI red | First pass | Points | Points per PR"
  echo "| $hdr |"
  echo "|$(sed 's/[^|][^|]*/---/g' <<<"$hdr")|"
  bench_store models-table --by "$by" <<<"$j"
}

# nearest_promotion_line: the one pair and class of `model-lane score --dry` (BENCH_PROMOTE_CMD) that fails the
# fewest bars, with each bar as that command words it (one `; ` clause is one failed bar); ties go to the class
# then the pair. The bars live in model-lane, so this reads its trainee lines (`trainee <class> <pair>: stays:
# <bar>; <bar>` or `: would promote`) and keeps no figure of its own. A pair with no classed work, a promoted
# class and a retire have no such line. A harness refusal (`stays: <why>`, every one names harnesses.json) is
# no bar and no distance: it ranks after every pair failing bars. Lines that name a verdict and match none of
# this read `?`, never "no pair".
nearest_promotion_line() {
  local out
  out=$($BENCH_PROMOTE_CMD 2>/dev/null) || { echo "- Nearest to promotion: ? (model-lane score --dry unreadable)"; return 0; }
  jq -Rrs '[split("\n")[] | select(startswith("trainee "))] as $lines
    | [$lines[] | capture("^trainee (?<cls>[a-z]+/[^ ]+) (?<pair>[^ ]+): (?<v>.*)$")?
      | select(.v | test("^(stays|would promote)"))
      | . + {why: (.v | sub("^stays( sent back)?: "; "")), clear: (.v | startswith("would promote"))}
      | . + {refused: ((.clear | not) and (.why | contains("harnesses.json")))}
      | . + {holds: (if .clear then 0 else (.why | split("; ") | length) end)}] as $rows
    | ($lines | map(select(test(": (stays|would promote)") and (test(": stays: no classed trainee work yet$") | not))) | length) as $verdicts
    | ($rows | sort_by([.refused, .holds, .cls, .pair]) | .[0]) as $n
    | if $n != null then
        (if $n.clear then "- Nearest to promotion: \($n.pair) \($n.cls) clears every bar, so the next `model-lane score` promotes it"
         elif $n.refused then "- Nearest to promotion: none; every pair with classed work is refused (\($n.pair): \($n.why))"
         else "- Nearest to promotion: \($n.pair) \($n.cls), held by: \($n.why)" end)
      elif $verdicts > 0 then "- Nearest to promotion: ? (model-lane score --dry trainee lines unreadable)"
      else "- Nearest to promotion: no trainee pair waits on a promotion bar" end' <<<"$out"
}

# trainee_days <now>: one line for each of the last 7 UTC days, newest first: the trainee items landed that day (done
# items with outcome landed, finished that day, that name a trainee or whose lane_run is a lane trainee run in
# BENCH_LANE_LOG, the pairs table's own join), and on a day with none the floor's causes from
# BENCH_TRAINEE_FLOOR_LOG (fleet-dispatch trainee_floor_record), so a day that landed nothing says why after the
# journal that held it rolled (ar-10582). An unreadable queue reads ?.
trainee_days() {
  local since items lanes
  since=$(date -u -d "@$(( $1 - 6 * 86400 ))" +%F)
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --keys "$DONE_KEYS_MODELS" --since "$since" 2>/dev/null) || { echo "- Last 7 days: ? (the queue's done items unreadable)"; return 0; }
  lanes=$(jq -cnR '[inputs | fromjson? | objects | select(.lane == "trainee") | .id | strings]' "$BENCH_LANE_LOG" 2>/dev/null) || lanes='[]'
  echo "- Last 7 days (UTC), trainee items landed, else why the floor started no trainee run that day:"
  jq -rnR --arg now "$1" --rawfile floor <(cat "$BENCH_TRAINEE_FLOOR_LOG" 2>/dev/null) --slurpfile lanes <(printf '%s\n' "$lanes") '
    ($lanes[0] | map({(.): true}) | add // {}) as $trainee_run
    | [inputs | fromjson? | objects | select(.outcome == "landed" and (.trainee != null or $trainee_run[.lane_run // ""]))
       | (.finished // "")[0:10]] as $landed
    | [$floor | split("\n")[] | fromjson? | objects] as $causes
    | range(0; 7) as $i
    | (($now | tonumber) - $i * 86400 | strftime("%Y-%m-%d")) as $d
    | ([$landed[] | select(. == $d)] | length) as $n
    | if $n > 0 then "  - \($d): \($n) landed"
      else ([$causes[] | select((.ts // "")[0:10] == $d) | "\(.why) (\(.host))"] | reduce .[] as $c ([]; if index([$c]) then . else . + [$c] end)) as $w
        | "  - \($d): 0 landed; " + (if $w == [] then "no floor cause recorded"
            elif ($w | length) > 3 then ($w[-3:] | join("; ")) + "; and \(($w | length) - 3) earlier"
            else ($w | join("; ")) end)
      end' <<<"$items"
}

# trainee_section <now>: the trainee ladder in the scorecard. Per pair (lane trainee in model-lane's log,
# the models table's own join): runs, approved (the batch review's ok), rejected (redo), landed (done ok
# with a PR, outcome landed). Then the pool and the floor as fleet-dispatch reads them (BENCH_TRAINEE_CMD),
# and the pair class nearest to promotion with the bars it still fails (nearest_promotion_line).
trainee_section() {
  local j p rows
  echo "## Trainee"
  echo
  echo "Free-model pairs on easy rows, over the last ${BENCH_QUEUE_DAYS} days: runs logged under lane trainee (a promoted pair's direct runs log there too, with no review), approved and rejected by the batch review or the run's own outcome, landed is done ok with a PR, split by what the review changed first (the item's \`review_fix\`: none, small; a landing the review did not record counts in neither, and a rejected diff is the Rejected column). Pool is the open agent-board rows a trainee takes, with the commonest refusal; floor is whether dispatch starts trainee runs at the time this scorecard ran, and why not (\`fleet-dispatch trainee-pool\`). Nearest to promotion is the pair and class that fails the fewest bars of \`model-lane score --dry\`, with each bar it fails. Last 7 days counts the trainee items landed each UTC day, and on a day with none names why the floor started no trainee run, each cause with the host whose pass logged it (\`trainee-floor.jsonl\` in the dispatch store)."
  echo
  if p=$($BENCH_TRAINEE_CMD 2>/dev/null) && bench_store trainee-pool <<<"$p" 2>/dev/null; then :
  else
    echo "- Pool and floor: ? (fleet-dispatch trainee-pool unreadable)"
  fi
  nearest_promotion_line
  trainee_days "$1"
  j=$(models_json "$1" lane) || { echo "- Pairs: ? (queue, outcomes or run-type profiles unreadable)"; return 0; }
  echo
  rows=$(bench_store trainee-pairs <<<"$j" 2>/dev/null) || { echo "- Pairs: no trainee runs in the window"; return 0; }
  echo "| Pair | Runs | Approved | Rejected | Landed | Landed as is | Landed with a small fix |"
  echo "|---|---|---|---|---|---|---|"
  printf '%s\n' "$rows"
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
# as in models_json; the other columns and the two extra rows: the fleet-bench skill, `skills`. The
# store op (src/bench/skills.rs) scores; this gathers what it reads.
skills_json() {
  local since reds nored= mv REDS_DAYS=$BENCH_QUEUE_DAYS; since=$(( $1 - BENCH_QUEUE_DAYS * 86400 ))
  reds=$(reds_json "$1") || nored=1   # reds_json said why; the reds columns read ?, the rest stands
  mv=$(bench_read ci_moved) || mv='{}'
  bench_store skills-json --days "$BENCH_QUEUE_DAYS" --skills-dir "$BENCH_SKILLS_DIR" --outcomes-dir "$BENCH_OUTCOMES_DIR" \
    --items <(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$since" +%F)" 2>/dev/null) \
    --reds <(printf '%s\n' "$reds") ${nored:+--no-reds} --ci "$CI" --moved "$mv"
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
  bench_store skills-table <<<"$j"
}

# landed_json <now> <project>: every queue item of the project finished ok with a PR in the last
# LANDED_DAYS, each tagged with what it is, where its row came from and what it was for, then scored
# by those three. kind is the item's type (the row grammar's, which agent-queue add records), else plan
# phase for an item of a plan chain, else untyped. source is its board row's (row_source, the rule inflow counts by; no row). target
# is the first that holds: kpi (a claim in effect.jsonl names its row or item:<slug>, or the row carried
# #kpi/), red (a red item: its red tag, a red( task, or a reds row), requested (#requested or
# #why/requested), why/<reason> (the last #why/ the row carried), else the ask behind the item (its plan's other
# phases' rows, then what filed it: the human is requested, a board row or an item is that one's target, a session is
# session, its own filing with no ask recorded; ask_target in src/bench/landed.rs), none. The row's tags are folded from
# its ingest events in order: the text an add or file wrote, then each tagged event's +# and -#, and the board line a
# start, run, done, edit, unstart or reopen wrote (a row inbox-triage filed carries its #why/ and priority only there:
# its filed event holds the line as the outbox wrote it, ar-8777).
# Per group: landed, share, dollars (gateway beats list, as in models_json) and their share, held (no
# outcome row says its PR was reverted), the KPI claims and their verdicts, and the reds and how they
# ended (`reds`; null when reds cannot be read). Counted, never judged. The store op (src/bench/landed.rs)
# scores; this gathers what it reads.
landed_json() {
  local t="$1" p="$2" since items reds nored= REDS_DAYS=$LANDED_DAYS
  since=$(( t - LANDED_DAYS * 86400 ))
  [ -r "$(ingest_path)" ] || { say "landed: the chain event log cannot be read ($BENCH_INGEST, or the lease holder's)"; return 1; }
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$since" +%F)" 2>/dev/null) \
    || { say "landed: the queue's done items cannot be read ($BENCH_DONE_ITEMS_CMD)"; return 1; }
  # reds_queue_lines reads the done items by the day they finished, the same days as above
  reds=$(reds_json "$t") || nored=1   # reds_json said why; the reds columns read null, the rest stands
  bench_store landed-json --project "$p" --days "$LANDED_DAYS" --now "$t" --outcomes-dir "$BENCH_OUTCOMES_DIR" \
    --ingest "$(ingest_path)" --items <(printf '%s\n' "$items") --effect <(effect_lines) \
    --reds <(printf '%s\n' "$reds") ${nored:+--no-reds}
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
  j=$(with_reads landed_json "$(now)" "$p") || return 1
  if [ "$json" = 1 ]; then printf '%s\n' "$j"; return 0; fi
  bench_store landed-table <<<"$j"
}

# source_attr <now> -> every claude-acct source over the last BENCH_QUEUE_DAYS, and which source each
# session and landed item spent from (store source-attr, src/bench/sources.rs, says how). Points and list
# dollars come from VictoriaMetrics (vm_map), since Prometheus keeps about 2 days and the landed counts
# cover the whole window. Every read runs at once (par_go); par_failed marks each that failed, so its
# part of the object reads null.
source_attr() {
  [ -z "${SOURCE_ATTR_JSON:-}" ] || { printf '%s\n' "$SOURCE_ATTR_JSON"; return 0; }   # the scorecard reads it once
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads source_attr "$@"; return; }
  local t="$1" days="$BENCH_QUEUE_DAYS" step="$BENCH_POINTS_STEP_MIN" since PAR PAR_PIDS no
  since=$(( t - days * 86400 ))
  par_open || return 1
  par_go sources no_stderr $BENCH_SOURCES_CMD
  par_go pts no_stderr vm_map account "sum by (account) (sum_over_time((clamp_min(max by (account) (claude_account_week_used_percent) - max by (account) (claude_account_week_used_percent offset ${step}m), 0))[${days}d:${step}m]))" "$t"
  # the earliest sample each account has in the window: a series younger than the window sums fewer days of rises
  par_go first no_stderr vm_map account "min by (account) (tfirst_over_time(claude_account_week_used_percent[${days}d]))" "$t"
  par_go usd no_stderr vm_map user_email "sum by (user_email) (increase(claude_code_cost_usage_USD_total[${days}d]))" "$t"
  par_go holds no_stderr $BENCH_HOLDS_CMD
  par_go items no_stderr bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$since" +%F)"
  par_wait
  mapfile -t no < <(par_failed sources pts first usd holds)
  bench_store source-attr --now "$t" --days "$days" --step "$step" "${no[@]}" \
    --sources "$PAR/sources" --pts "$PAR/pts" --first "$PAR/first" --usd "$PAR/usd" --holds "$PAR/holds" \
    --harnesses "$BENCH_HARNESSES" --outcomes-dir "$BENCH_OUTCOMES_DIR" --items "$PAR/items"
}

# sources_json <now> -> source_attr without the per-session map; rc 1 when the sources are unreadable
sources_json() {
  source_attr "$1" | bench_store sources-brief
}

# sources_section <now>: the sources table, in the scorecard
sources_section() {
  local j
  echo "## Sources"
  echo
  echo "Every model source \`claude-acct\` lists, over the last ${BENCH_QUEUE_DAYS} days. Points are percent points of the source's own window used (the sum of its rises), so a plan and a budget compare in one unit; a key spends inside its parent pool, so the pool's points hold its keys'. Dollars: list is the API list price, no money paid on a plan (Claude Code's own counter for a Claude account, the harnesses.json price table for Codex and agy, which has none yet, so agy reads -), gateway is metered spend. Landed is queue items done ok with a PR, by the source they ran on. Dollars and PRs per point say what a point of each source buys: the number a purchase is decided on."
  echo
  j=$(sources_json "$1") || { echo "- sources: ? (claude-acct status unreadable)"; return 0; }
  bench_store sources-table <<<"$j"
}

cmd_sources() {
  local j json=0
  case "${1:-}" in
    '') ;;
    --json) json=1 ;;
    *) say "usage: fleet-bench sources [--json]"; return 2 ;;
  esac
  j=$(sources_json "$(now)") || { say "the sources are unreadable (claude-acct status)"; return 1; }
  if [ "$json" = 1 ]; then printf '%s\n' "$j"; else bench_store sources-table <<<"$j"; fi
}

# sizes_run <now> [--json|--check] -> the size calibration and per-kind cycle time over BENCH_SIZES_DAYS as
# tables, or with a flag as store sizes' JSON or its band row (src/bench/sizes.rs says how each is
# computed). The done queue items are read here, the earlier of the two windows back; the roadmaps are
# asked by the store, one a project the items name. Fails, printing nothing, when the items cannot be read
# (70 when this read failed).
sizes_run() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads sizes_run "$@"; return; }
  local t="$1" since bsince items
  shift
  since=$(( t - BENCH_SIZES_DAYS * 86400 )) bsince=$(( t - BENCH_BANDS_DAYS * 86400 ))
  items=$(mktemp "$BENCH_READ_CACHE/items.XXXXXX") || return 1
  bench_read $BENCH_DONE_ITEMS_CMD --keys "$DONE_KEYS_SIZES" --since "$(date -d "@$(( since < bsince ? since : bsince ))" +%F)" >"$items" 2>/dev/null || return 70
  bench_store sizes --now "$t" --days "$BENCH_SIZES_DAYS" --bands-days "$BENCH_BANDS_DAYS" --min "$BENCH_SIZES_MIN" \
    --items "$items" --roadmap-cmd "$BENCH_ROADMAP_CMD" "$@"
}

# sizes_section <now>: the size calibration, the band row and the per-kind cycle time, in the scorecard
sizes_section() {
  echo "## Sizes and kinds"
  echo
  echo "Queue items finished in the last ${BENCH_SIZES_DAYS} days, joined through their \`row:\` to the row's size and kind on its roadmap. Work is the items' work_min (minutes a session was working). A size is calibrated at ${BENCH_SIZES_MIN} or more items; its measured weight is its median work over the base size's, to set beside the weight the rollups use. Cycle is started to finished, lead is queued to finished."
  echo
  local rc=0
  sizes_run "$1" || rc=$?
  case "$rc" in
    0) ;;
    70) echo "- sizes: ? (the done queue items are unreadable)" ;;
    *) echo "- sizes: ? (fleet-bench store sizes failed, exit $rc)" ;;
  esac
}

# sizes [--json|--check]: --check prints the band row and exits 1 when it is inverted, 2 when the
# closes are unreadable. A thin window (a band under BENCH_SIZES_MIN items) exits 0, unlike
# startup --check's blind recorder: a quiet week leaves the rubric unmeasured, not wrong.
cmd_sizes() {
  local rc=0
  case "${1:-}" in ""|--json|--check) ;; *) say "usage: fleet-bench sizes [--json|--check]"; return 2 ;; esac
  sizes_run "$(now)" "$@" || rc=$?
  if [ "$rc" = 70 ]; then
    say "sizes: the done queue items are unreadable"
    rc=1; [ "${1:-}" != --check ] || rc=2
  fi
  return "$rc"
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
    # close_to_start_p90_s off the lease holder is UNKNOWN too: its room log is the holder's (close_unreadable);
    # a breach of another KPI it matched still reads 1, and names the unknown one as well.
    kpi_past "$t" || { close_unreadable "$t"; return 1; }
    close_unreadable "$t" || return 2
    # a chain KPI it could not count is UNKNOWN to Sentinel, never clear (chain_check)
    [ -z "${KPI_CHECK_CHAIN:-}" ] || chain_check "$(jq -c --arg k "$KPI_CHECK_CHAIN" 'with_entries(select(.key | IN($k | splits(" "))))' <<<"$t")" "$KPI_CHECK_COUNTS"
    return
  fi
  if [ "$vitals" = 1 ]; then
    if [ "$json" = 1 ]; then vitals_json "$t"; else vitals_table "$t"; fi
  elif [ "$json" = 1 ]; then jq -c . <<<"$t"; else kpi_table "$t"; fi
}

# inflow [--project P] [--days N] [--json] -- every open agent-lane row of a project attributed to the source
# that filed it, and each source's arrivals per day, how its arrivals ended and the age of its open rows
# (store inflow, src/bench/inflow.rs; the chain events are read by src/bench/events.rs, as churn reads them).
cmd_inflow() {
  local project=agent-runtime days=$INFLOW_DAYS json_flag=() ingest
  while [ $# -gt 0 ]; do
    case "$1" in
      --project) project=${2:?--project needs a name}; shift ;;
      --days) days=${2:?--days needs a number}; shift ;;
      --json) json_flag=(--json) ;;
      *) say "usage: fleet-bench inflow [--project P] [--days N] [--json]"; return 2 ;;
    esac
    shift
  done
  case "$days" in ""|*[!0-9]*|0) say "inflow: --days is a whole number of days"; return 2 ;; esac
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_inflow --project "$project" --days "$days" "${json_flag[@]}"; return; }
  bench_read $BENCH_BOARD_CMD 2>/dev/null > "$BENCH_READ_CACHE/inflow.board" || :
  ingest=$(ingest_path)
  [ -r "$ingest" ] || { say "inflow: the chain event log cannot be read ($BENCH_INGEST, or the lease holder's)"; return 1; }
  bench_store inflow --ingest "$ingest" --board "$BENCH_READ_CACHE/inflow.board" --project "$project" \
    --days "$days" --now "$(now)" "${json_flag[@]}"
}

# churn [--days N] [--json|--check] -- agent-runtime's churn a local day, oldest first: N complete days and today so far.
# --check prints nothing when it holds; when filed exceeded closed on each of the last CHURN_RUN_DAYS complete days it prints those days and exits 1.
cmd_churn() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_churn "$@"; return; }
  local days=7 check=0 mode=
  while [ $# -gt 0 ]; do
    case "$1" in
      --days) days=${2:?--days needs a number}; shift ;;
      --json) [ "$check" = 1 ] || mode=--json ;;
      --check) check=1; mode=--check ;;
      *) say "usage: fleet-bench churn [--days N] [--json|--check]"; return 2 ;;
    esac
    shift
  done
  case "$days" in ""|*[!0-9]*|0) say "churn: --days is a whole number of days"; return 2 ;; esac
  [ "$check" = 0 ] || [ "$days" -ge "$CHURN_RUN_DAYS" ] || days=$CHURN_RUN_DAYS
  [ -r "$(ingest_path)" ] || { say "churn: the chain event log cannot be read ($BENCH_INGEST, or the lease holder's)"; [ "$check" = 0 ] && return 1; return 2; }
  churn_reads bench_store churn --now "$(now)" --days "$days" --run-days "$CHURN_RUN_DAYS" ${mode:+"$mode"}
}

# startup [--json|--check] -- Claude Code start times over the last startup_rolling_n (20) starts:
# the medians of ready, process (harness boot) and hook ms, each hook phase and each MCP server's
# spawn. The threshold and window are kpi-thresholds keys, the same startup_ready_ms_p50_max the KPI
# table uses. --check is the claude-startup watch's probe: exit 1 past the threshold, 2 when no
# SessionStart row (a resume counts) is newer than startup_stale_h (48) or the newest start has no
# ready time: a quiet or blind recorder trips too.
cmd_startup() {
  case "${1:-}" in ""|--json|--check) ;; *) say "usage: fleet-bench startup [--json|--check]"; return 2 ;; esac
  bench_store startup --now "$(now)" --limits <(kpi_limits) --starts "$CLAUDE_STARTUP_LOG" ${1:+"$1"}
}

# effect <T | owner/repo#N> [--days N] [--compare C] [--json] -- what changed after a change landed:
# each windowed KPI over the N days (BENCH_EFFECT_DAYS, 14) up to T against the N days after it. A
# PR is read as its merge time. Verdict per KPI: improved or regressed when it moved more than
# BENCH_EFFECT_FLAT (10%) the way better says, flat inside that, pending until the after window has
# ended, - when either side has no value. control is the same split at C, a time with no such
# change (default T - N days, the drift just before it), and net is the verdict unless control
# moved the same way, when it reads "as control": the KPI was moving anyway. A rework KPI reads
# each side lag days later (src/bench/kpi.rs), so it is pending that much longer. Many changes land in any
# window, so even net is a lead to look at, never proof one change did it.
cmd_effect() {
  local ref='' days="$BENCH_EFFECT_DAYS" json=0 t info compare=''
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
  local cmp text=1
  [ "$json" = 0 ] || text=''
  cmp=$(throughput_epoch "${compare:-$((t - days * 86400))}") || { say "effect: cannot read the compare time ${compare:-T - $days days}"; return 2; }
  # a control split within N days of T would hold the change it is the control for
  [ $(( cmp > t ? cmp - t : t - cmp )) -ge $((days * 86400)) ] || { say "effect: --compare must be $days days or more from the change"; return 2; }
  kpi_store kpi-effect --ref "$ref" --at "$t" --compare "$cmp" --days "$days" --now "$(now)" --flat "$BENCH_EFFECT_FLAT" ${text:+--text}
}
