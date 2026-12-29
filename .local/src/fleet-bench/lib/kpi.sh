# shellcheck shell=bash
# fleet-bench lib/kpi.sh: KPI values and their breakdowns: the kpi subcommand; effect, models, queue, requests, inflow, churn, sources, sizes, skills and landed are native (src/fleet/src/bench/native).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# kpi_live <now> -> the comms, judge, ask, sandbox, pool, close-to-start, churn and owners KPIs and unrecorded_model_share as one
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
  par_go unrecorded bench_store unrecorded-read --now "$1" --read-cache "$BENCH_READ_CACHE"
  par_go pool pool_reads "$1"
  churn_go
  par_wait
  mapfile -t no < <(par_failed asks merges)
  bench_store kpi-live --at "$1" "${no[@]}" --ingest "$(bench_store ingest-path --read-cache "${BENCH_READ_CACHE:?}")" --merges "$PAR/merges" \
    --asks "$PAR/asks" --comms "$PAR/comms" --judge "$PAR/judge" --owners "$PAR/owners" --unrecorded "$PAR/unrecorded" \
    --calls "$BENCH_CALLS" --pool "$PAR/pool" --room "$BENCH_ROOM_LOG" --read-cache "$BENCH_READ_CACHE"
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
  "$@" "${no[@]}" --ingest "$(bench_store ingest-path --read-cache "${BENCH_READ_CACHE:?}")" --merges "$PAR/merges"
}

# kpi_unreadable <kpi json> -- rc 2 and an unreadable: line for each KPI in it this machine cannot count now (native/ledger_run.rs)
kpi_unreadable() { bench_store kpi-unreadable --now "$(now)" <<<"$1"; }

# kpi_canary -> the canary score rows file, or /dev/null when there are none
kpi_canary() { [ -s "$CANARY" ] && printf '%s' "$CANARY" || printf /dev/null; }

# kpi_tokens -> each nightly token-usage snapshot (agent-usage tokens snapshot is its one writer), cut
# to the token KPIs' inputs, one a line; nothing when there are none
kpi_tokens() {
  local f=("$BENCH_TOKENS_DIR"/[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9].json)
  [ -e "${f[0]}" ] || return 0
  jq -c '{date, merged_prs, compactions, hand_to_compact, context_split, reads, hub_opens, start_context_median, sessions: ([.by_kind[]?.sessions | numbers] | add),
           totals: (.totals // {} | {responses, context, cache_write, tool_chars, tool_calls})}' "${f[@]}" 2>/dev/null || true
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
    --counts <(bench_store kv-json <<<"$2") --limits <(kpi_limits) --live <(printf '%s\n' "$cm") --counted-keys "$KPI_NOW" \
    --live-keys "$KPI_COMMS $KPI_JUDGE $KPI_ASKS $KPI_SANDBOX $KPI_POOL $KPI_CLOSE unrecorded_model_share $KPI_CHURN" --owner-keys "$KPI_OWNERS"
}

# kpi_trend <now> <days> -> one object a day, oldest first: {date, <kpi>: its 7d value as of that
# day's end}. The outcome rows are the history, so a trend needs no store of its own.
kpi_trend() { churn_reads kpi_store kpi-trend --at "$1" --days "$2"; }

# kpi_table <kpi json> -> the markdown table kpi prints and the scorecard carries
kpi_table() { bench_store kpi-table --days "$BENCH_QUEUE_DAYS" <<<"$1"; }

# vitals_json <kpi json> -> the BENCH_VITALS rows in their order, each with the question it answers. A key
# kpi_json does not carry stays as a row with no value: a dropped row reads as a healthy one.
vitals_json() { bench_store vitals --spec "$BENCH_VITALS" <<<"$1"; }

# vitals_table <kpi json> -> the front page: the scorecard's first table and `kpi --vitals`
vitals_table() { bench_store vitals --spec "$BENCH_VITALS" --form table <<<"$1"; }

# wakes_lines -> the calls-per-wake lines under the KPI table, from `agent-usage wakes` over the
# scorecard window. Each API call re-reads the session's whole context, so calls per wake is the cost.
# A background-task wake whose run passed has nothing left to decide: its target is WAKE_CALLS_TARGET.
# queue_stats <now>: agent-queue's own stats over the last BENCH_QUEUE_DAYS days, or a failure
# when it cannot be read. agent-queue owns the store and the formulas; this only reads them.
queue_stats() { BENCH_QUEUE_DAYS=$BENCH_QUEUE_DAYS bench_store queue-read --now "$1"; }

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

# nearest_promotion_line: the one pair and class of `model-lane score --dry` (BENCH_PROMOTE_CMD) that fails the
# fewest bars, with each bar as that command words it (one `; ` clause is one failed bar); ties go to the class
# then the pair. The bars live in model-lane, so this reads its trainee lines (`trainee <class> <pair>: stays:
# <bar>; <bar>` or `: would promote`) and keeps no figure of its own. A pair with no classed work, a promoted
# class and a retire have no such line. A harness refusal (`stays: <why>`, every one names harnesses.json) is
# no bar and no distance: it ranks after every pair failing bars. Lines that name a verdict and match none of
# this read `?`, never "no pair". A class whose kind (the word before the `/`) kinds.json bars to trainees
# is no pair the floor can feed, so it is dropped (store nearest-promotion, by dispatch's own kind rule).
nearest_promotion_line() {
  local out
  out=$($BENCH_PROMOTE_CMD 2>/dev/null) || { echo "- Nearest to promotion: ? (model-lane score --dry unreadable)"; return 0; }
  bench_store nearest-promotion --kinds "$BENCH_KINDS" <<<"$out" || echo "- Nearest to promotion: ? (store nearest-promotion unreadable)"
}

# trainee_days <now>: one line for each of the last 7 UTC days, newest first: the items a free agent landed that
# day (done items with outcome landed, finished that day, whose lane_run is a lane trainee run in BENCH_LANE_LOG,
# the pairs table's own join, and whose agent is not claude: a row it redid, or landed for a trainee, keeps the
# item's trainee field), and on a day with none the floor's causes from BENCH_TRAINEE_FLOOR_LOG (fleet-dispatch
# trainee_floor_record), so a day that landed nothing says why after the journal that held it rolled (ar-10582).
# The read starts a day before the oldest day: --since goes by the done/<date> an item is filed under, and one
# filed late on the day before can finish on the oldest day (ar-11531); the store keeps only the 7 days' finishes.
# An unreadable queue reads ?.
trainee_days() {
  local items
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --keys "$DONE_KEYS_MODELS" --since "$(date -u -d "@$(( $1 - 7 * 86400 ))" +%F)" 2>/dev/null) || { echo "- Last 7 days: ? (the queue's done items unreadable)"; return 0; }
  bench_store trainee-days --now "$1" --lanes "$BENCH_LANE_LOG" --floor "$BENCH_TRAINEE_FLOOR_LOG" <<<"$items"
}

# trainee_section <now>: the trainee ladder in the scorecard. Per pair (lane trainee in model-lane's log,
# the models table's own join): runs, approved (the batch review's ok), rejected (redo), landed (done ok
# with a PR, outcome landed). Then the pool and the floor as fleet-dispatch reads them (BENCH_TRAINEE_CMD),
# and the pair class nearest to promotion with the bars it still fails (nearest_promotion_line).
trainee_section() {
  local j p rows
  echo "## Trainee"
  echo
  echo "Free-model pairs on easy rows, over the last ${BENCH_QUEUE_DAYS} days: runs logged under lane trainee (a promoted pair's direct runs log there too, with no review), approved and rejected by the batch review or the run's own outcome, landed is done ok with a PR, split by what the review changed first (the item's \`review_fix\`: none, small; a landing the review did not record counts in neither, and a rejected diff is the Rejected column). Pool is the open agent-board rows a trainee takes, with the commonest refusal; floor is whether dispatch starts trainee runs at the time this scorecard ran, and why not (\`fleet-dispatch trainee-pool\`). Nearest to promotion is the pair and class that fails the fewest bars of \`model-lane score --dry\`, with each bar it fails. Last 7 days counts the items a free agent landed each UTC day (a row Claude landed, its redo of a rejected diff or its landing of an approved one, is not one), and on a day with none names why the floor started no trainee run, each cause with the host whose pass logged it (\`trainee-floor.jsonl\` in the dispatch store)."
  echo
  if p=$($BENCH_TRAINEE_CMD 2>/dev/null) && bench_store trainee-pool <<<"$p" 2>/dev/null; then :
  else
    echo "- Pool and floor: ? (fleet-dispatch trainee-pool unreadable)"
  fi
  nearest_promotion_line
  trainee_days "$1"
  j=$(bench_store models-read --now "$1" --by lane --read-cache "$BENCH_READ_CACHE") || { echo "- Pairs: ? (queue, outcomes or run-type profiles unreadable)"; return 0; }
  echo
  rows=$(bench_store trainee-pairs <<<"$j" 2>/dev/null) || { echo "- Pairs: no trainee runs in the window"; return 0; }
  echo "| Pair | Runs | Approved | Rejected | Landed | Landed as is | Landed with a small fix |"
  echo "|---|---|---|---|---|---|---|"
  printf '%s\n' "$rows"
}

# sources_json <now> -> source-read without the per-session map; rc 1 when the sources are unreadable
sources_json() {
  bench_store source-read --now "$1" --read-cache "${BENCH_READ_CACHE:-}" | bench_store sources-brief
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

# sizes_run <now> [--json|--check] -> the size calibration and per-kind cycle time over BENCH_SIZES_DAYS as
# tables, or with a flag as store sizes' JSON or its band row (src/bench/sizes.rs says how each is
# computed). The store op sizes-run (src/bench/native/reads.rs) reads the done queue items, the earlier of
# the two windows back; the roadmaps are asked by the store, one a project the items name. Fails, printing
# nothing, when the items cannot be read (70 when this read failed).
sizes_run() { bench_store sizes-run --now "$1" --read-cache "${BENCH_READ_CACHE:-}" "${@:2}"; }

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

cmd_kpi() {
  local json=0 vitals=0 at='' trend='' check='' re='' t
  local KPI_CHECK_CHAIN   # unset: kpi_now counts the chain now (ledger_now)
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
  # a --check is a Sentinel probe: the chain KPIs its ERE names read the pass's chain count (store chain-snapshot), which
  # ledger_now prints under kpi_now; one that failed (a lock wait past CHAIN_LOCK_WAIT_S) is no reading, so the
  # check below says unreadable. An ERE jq cannot read counts now and fails at the filter below.
  if [ -n "$check" ]; then
    KPI_CHECK_CHAIN=$(jq -rn --arg re "$re" --arg k "$KPI_CHAIN" '[$k | splits(" ") | select(test($re))] | join(" ")' 2>/dev/null) || unset KPI_CHECK_CHAIN
    # shellcheck disable=SC2086  # KPI_CHECK_CHAIN is a space-separated key list
    [ -z "${KPI_CHECK_CHAIN:-}" ] || KPI_CHECK_COUNTS=$(bench_store chain-snapshot --now "$t" -- $KPI_CHECK_CHAIN) || KPI_CHECK_COUNTS=''
  fi
  if [ -n "$at" ]; then t=$(kpi_json "$t" "" '{}'); else t=$(kpi_now "$t"); fi || return 1
  if [ -n "$check" ]; then
    # A scope that names no KPI is a typo, not a pass: a watch on it would never trip.
    t=$(jq -c --arg re "$re" 'with_entries(select(.key | test($re)))' <<<"$t") || { say "kpi: --check takes an ERE"; return 2; }
    [ "$t" != "{}" ] || { say "kpi: no KPI matches $re"; return 2; }
    # a KPI this machine cannot count is UNKNOWN too; a breach of another it matched still reads 1, and names it as well
    bench_store kpi-past <<<"$t" || { kpi_unreadable "$t"; return 1; }
    kpi_unreadable "$t" || return 2
    # a chain KPI it could not count is UNKNOWN to Sentinel, never clear (store chain-unread)
    [ -z "${KPI_CHECK_CHAIN:-}" ] || bench_store chain-unread --counts <(printf '%s\n' "$KPI_CHECK_COUNTS") <<<"$(jq -c --arg k "$KPI_CHECK_CHAIN" 'with_entries(select(.key | IN($k | splits(" "))))' <<<"$t")"
    return
  fi
  if [ "$vitals" = 1 ]; then
    if [ "$json" = 1 ]; then vitals_json "$t"; else vitals_table "$t"; fi
  elif [ "$json" = 1 ]; then jq -c . <<<"$t"; else kpi_table "$t"; fi
}
# Rust or bash: Rust, `src/bench/`: the compute is there, and the gathering that stayed bash goes with the entry | carried by: ar-8112 (P38) | system: telemetry
