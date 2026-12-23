# shellcheck shell=bash
# fleet-bench lib/core.sh: Shared helpers every concern and fleet-triage call: now, the parallel-read and bench_read wrappers, bench_store (the binary's readers), outcome and CI window readers, kv_json, effect_lines, kpi_now, canary_tasks, the Prometheus snapshot readers, usage and main (the subcommand dispatch).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# agent-proof.sh owns the agentctl state dir and the last-outcome contract.
proof_lib() {
  local lib="${BENCH_LIB_DIR:-$HOME/.local/lib}/agent-proof.sh"
  # shellcheck source=/dev/null
  [ -f "$lib" ] && . "$lib"
}

report_outcome() { proof_lib && proof_outcome "$NAME" "$@"; }

now() { printf '%s' "${BENCH_NOW:-$(date +%s)}"; }

# with_reads <cmd...>: run the command inside one read cache (BENCH_READ_CACHE), removed after it,
# so the counts it takes read one snapshot of each source and read it once. Nested, it joins the
# open one. The concurrent sections of par_go keep their output in it too.
with_reads() {
  [ -z "${BENCH_READ_CACHE:-}" ] || { "$@"; return; }
  local BENCH_READ_CACHE rc traps
  traps=$(trap -p TERM INT HUP)
  BENCH_READ_CACHE=$(mktemp -d "${TMPDIR:-/tmp}/fleet-bench-reads.XXXXXX") || return 1
  trap 'rm -rf -- "$BENCH_READ_CACHE"; exit 143' TERM INT HUP
  "$@"; rc=$?
  trap - TERM INT HUP; eval "$traps"
  rm -rf -- "$BENCH_READ_CACHE"
  return "$rc"
}

# bench_read [--once] <cmd...> -> the command's output and status. Under with_reads each distinct command
# line runs once and every later caller gets that answer, a concurrent section included (it waits
# on the lock); outside one, the command just runs. A failed read is not kept, so the next caller
# tries it again; with --once the failure is kept too, for a read whose caller has an answer for
# "unread" and would only pay the failure again (the slots read, 0.9 s to fail on a host that
# cannot reach the workstation, ar-9142). The queue's done read alone is about 3 s and 10 MB, and
# the KPIs took it four times (ar-4590). A Rust reader keeps the same files (src/bench/sources_read.rs read_cached),
# so the two share one answer.
bench_read() {
  local once=0
  [ "${1:-}" != --once ] || { once=1; shift; }
  [ -n "${BENCH_READ_CACHE:-}" ] && command -v flock >/dev/null || { "$@"; return; }
  local f rc=0
  f="$BENCH_READ_CACHE/read.$(printf '%s\0' "$@" | sha1sum | cut -d' ' -f1)"
  {
    flock 9
    if [ "$once" = 1 ] && [ -e "$f.rc" ]; then
      rc=$(<"$f.rc"); rc=${rc:-1}
    elif [ ! -e "$f.ok" ]; then
      "$@" >"$f.out" 9>&- || rc=$?
      # the status of the run whose output .out holds; only a --once caller reads it
      if [ "$rc" -eq 0 ]; then : >"$f.ok"; rm -f -- "$f.rc"; else echo "$rc" >"$f.rc"; fi
    fi
    cat "$f.out"   # under the lock: a caller retrying a failed read rewrites the file
  } 9>"$f.lock"
  return "$rc"
}

# queue_view <agent-queue list args...> -> `agent-queue list --json <args>`, the queue reads of BENCH_ITEMS_CMD,
# BENCH_DONE_ITEMS_CMD, BENCH_ALL_ITEMS_CMD, TRIAGE_ITEMS_CMD, and the plan counts' own (bench/native/plan_links.rs). Inside a chain count (BENCH_QUEUE_SINCE, a
# day, set by chain_share under with_reads) a view of `--state S [--since D] [--brief]` with D at or after that day is cut
# from one `--state all --since BENCH_QUEUE_SINCE` listing read through bench_read, by list_files' rule: a live item by its
# state, a done one by the day directory it finished in, today's with no --since. A --brief view keeps the whole task, a
# superset no done reader reads (ar-9435). A cut view keeps the listing's order, not agent-queue's order for those states (done
# items share its class-mix interleave): no chain counter reads an item's place, only sets and counts. A --keys read (a month of headers), --date or an older day lists on its own:
# one 28-day full listing is 14.6 CPU-s, more than the seven listings it would replace, 17 CPU-s (ar-9440). A Rust reader
# lists in its own process (src/bench/own_reads.rs), and one handed BENCH_QUEUE_SINCE as --share cuts it the same way (items::shared_cut).
queue_view() {
  local share=${BENCH_QUEUE_SINCE:-} state=active since="" states out args=("$@")
  [ -n "$share" ] && [ -n "${BENCH_READ_CACHE:-}" ] || { agent-queue list --json --cached "$@"; return; }
  while [ $# -gt 0 ]; do
    case "$1" in
      --state) state=${2:-}; shift 2 || break ;;
      --since) since=${2:-}; shift 2 || break ;;
      --brief) shift ;;
      *) break ;;
    esac
  done
  case "$state" in
    active) states="review running queued" ;;
    all) states="review running queued done" ;;
    queued | running | review | done) states=$state ;;
    *) states="" ;;
  esac
  if [ $# -gt 0 ] || [ -z "$states" ] || { [ -n "$since" ] && { [[ ! "$since" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || [[ "$since" < "$share" ]]; }; }; then
    agent-queue list --json --cached "${args[@]}"; return
  fi
  out=$(bench_read agent-queue list --json --cached --state all --since "$share") || return
  # a done item with no file says the listing changed shape: fail the read rather than count it in no window
  bench_store queue-view --states "$states" --since "${since:-$(date +%F)}" <<<"$out"
}

# chain_share <now> <counter> [<args>...] -> the counter run with every queue_view cut from one listing: back to the oldest
# day a chain count reads but lead-read's --keys read, the reds (REDS_DAYS) or the done links (CHAIN_DAYS + 1). A
# reader that asks further back lists on its own (queue_view), so a longer window costs a listing, never a count.
chain_share() {
  local BENCH_QUEUE_SINCE days=$((REDS_DAYS > CHAIN_DAYS + 1 ? REDS_DAYS : CHAIN_DAYS + 1))
  BENCH_QUEUE_SINCE=$(date -d "@$(($1 - days * 86400))" +%F) || return 1
  "${@:2}"
}

# Concurrent sections, inside with_reads: par_open (after `local PAR PAR_PIDS`) makes the caller's
# dir, par_go <name> <cmd...> starts one section with its stdout in $PAR/<name> and its exit status
# in $PAR/<name>.rc, par_wait waits for them all, par_failed names the ones that failed. The caller
# prints the files in its own order, so the output is the serial one.
par_open() { PAR=$(mktemp -d "$BENCH_READ_CACHE/par.XXXXXX") && PAR_PIDS=(); }

par_go() { local n=$1; shift; { "$@" >"$PAR/$n"; echo "$?" >"$PAR/$n.rc"; } & PAR_PIDS+=("$!"); }

par_wait() { wait "${PAR_PIDS[@]}"; }

# par_failed <name>... -> --no-<name>, one a line, for each named section that did not exit 0, after
# par_wait: the switch a store op reads as "that input is unknown", never as empty.
par_failed() { local n; for n; do [ "$(cat "$PAR/$n.rc" 2>/dev/null)" = 0 ] || echo "--no-$n"; done; }

# bench_store <op> ... -> the fleet-bench binary's native reader (.local/src/fleet/src/bench/cli.rs lists the ops).
bench_store() { "$SPLIT_BIN/fleet-bench" store "$@"; }

# outcomes_newest [<rows file>] [<keep>] -> the newest session-outcomes line per string session_id (its own reader
# rule: the last line that names it, files in C glob order), in session_id order; with a file, only the sessions
# its rows' session_id names; with <keep> (a jq filter), each newest line cut to what it gives. The binary folds
# the store (66k lines, 97 MB) in one pass and holds only the newest line per session; the jq reduce it replaced
# took 1.3 s and peaked at 1 GB when it slurped (ar-5068, agent-web-bug-bash-1207). A store the binary cannot read
# fails the call, as the jq did; pipefail in the subshell keeps that failure past the jq after it.
outcomes_newest() {
  (set -o pipefail; bench_store outcomes-newest --dir "$BENCH_OUTCOMES_DIR" ${1:+--rows "$1"} | jq -c "${2:-.}")
}

# outcomes_by_session <keep> -> {session_id: the newest outcome line cut to <keep>}, picked as outcomes_newest picks.
outcomes_by_session() {
  # shellcheck disable=SC2016 # $k and $v are jq variables
  (set -o pipefail; bench_store outcomes-newest --dir "$BENCH_OUTCOMES_DIR" | jq -cn 'reduce (inputs | [.session_id, ('"$1"')]) as [$k, $v] ({}; .[$k] = $v)')
}

# outcomes_latest -> the newest outcome row of each session, one line each, cut to session_id and what models_json
# reads, which folds the lines of the sessions its items name (ar-9434). prs keeps each PR's
# escape facts as session-outcomes recorded them: reverted (its PR index), fixed (rework.verified: a later fix
# that rewrote its lines and names it), state (MERGED is a PR those facts were read for) and final (the row's,
# read once the session was SO_FINAL_DAYS old, so past the window a revert is looked for in). A field only one
# other reader needs is that reader's own keep: carried here, activity alone added 64 MB to the models slurp (ar-8478).
outcomes_latest() {
  (set -o pipefail; bench_store outcomes-newest --dir "$BENCH_OUTCOMES_DIR" | bench_store outcomes-latest)
}

# ci_claimed -> the pr-ci rows a session claims; a repo with sections also holds every other merged
# PR, and only `sections` and the review itself read those
ci_claimed() { [ ! -s "$CI" ] || jq -c "$JQ_LIB"'select(claimed)' "$CI"; }

# vm_map <label> <promql> <epoch> -> prom_map read from VictoriaMetrics (vm_q), for a window of days that
# Prometheus no longer holds
vm_map() {
  [ -z "${BENCH_PROM_TSV:-}" ] || return 1
  vm_q "$2" "$3" | jq -ce --arg l "$1" '[.data.result[] | {key: (.metric[$l] // "-"), value: (.value[1] | tonumber)}] | from_entries'
}

# runner_off <conf> -> succeeds when the runner is switched off: its conf's ENABLED=no, or a live
# override of runner.<name>.ENABLED (the settings registry), as `agentctl enabled` reads it.
runner_off() {
  [ "$(agent-core settings runner-enabled "$(basename "$1" .conf)" "$1")" = no ]
}

# scheduled_runner <conf> -> the runner's name, failing for one fired by hand. fleet-liveness's
# roster: a retired runner keeps its state dir, and a conf with no SCHEDULE or AUTOSTART=yes is
# fired by hand, so neither can count as bad. The caller has already skipped KIND=call and ENABLED=no.
scheduled_runner() {
  local name
  grep -qE '^SCHEDULE=["'"'"']?[^"'"'"' ]' "$1" || grep -qE '^AUTOSTART=["'"'"']?yes' "$1" || return 1
  name=$(sed -n '/^NAME=/{s///p;q;}' "$1")
  printf '%s\n' "${name:-$(basename "$1" .conf)}"
}

# bench_profile -> sets BENCH_PROFILE to the profile `notes config` names unless it is set; fails with none
bench_profile() {
  [ -n "${BENCH_PROFILE:-}" ] || BENCH_PROFILE=$(notes config 2>/dev/null | awk '$1 == "profile" { print $2; exit }')
  [ -n "$BENCH_PROFILE" ]
}

# kpi_now <now> -> kpi_json as of now, its ledger counts and live KPIs taken at once
kpi_now() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads kpi_now "$@"; return; }
  local PAR PAR_PIDS
  par_open || return 1
  par_go counts ledger_counts
  par_go live kpi_live "$1"
  par_wait
  kpi_json "$1" "$(cat "$PAR/counts")" "$(cat "$PAR/live")"
}

# kpi_lines -> the bars of KPI_THRESHOLDS as name=value lines, each under its live kpi.<name> setting (agent-core settings kpi-lines): the one
# reading of them; nothing for an unreadable file, so a caller keeps its no-bars path
kpi_lines() { agent-core settings kpi-lines "$KPI_THRESHOLDS"; }

# kpi_limits -> the bars as one object (kpi_lines through vals.rs kv_json), {} when KPI_THRESHOLDS is unreadable: what each store op's --limits reads
kpi_limits() { bench_store kpi-limits; }

effect_lines() { cat "$EFFECT" 2>/dev/null || true; }

# throughput_epoch <text> -> an epoch, from an epoch or anything `date -d` reads
throughput_epoch() { [[ "$1" =~ ^[0-9]+$ ]] && printf '%s' "$1" || date -d "$1" +%s; }

# The canary verb is native (src/fleet/src/bench/canary_cmd, P248); these four are what fleet-triage's canary queue calls, one-line wrappers until it is ported (P23).
# canary_tasks [id...] -> one compact task a line, by id (every listed id must exist); none: every hand-made and harvested task, a hand-made id first
canary_tasks() { bench_store canary-tasks --dir "$BENCH_CANARY_DIR" --harvest-dir "${BENCH_CANARY_HARVEST_DIR:-}" -- "$@" || return 2; }
# canary_source_why <harness> <model> -> why the harness's source takes no canary of the model now (a provider hold in CANARY_HOLDS, no room); rc 1 when it does
canary_source_why() { bench_store canary-source-why --harnesses "$BENCH_HARNESSES" --room "$BENCH_ROOM_CMD" --holds "${CANARY_HOLDS:-null}" -- "$@"; }
# canary_retire -> cancels the queued canary items of an earlier week than canary_week (a context: ablation cell is kept); rc 1 when one could not be cancelled
canary_retire() { bench_store canary-retire --week "$(canary_week)"; }
canary_week() { date -d "@$(now)" +%Gw%V; }

# What is red now, the cleanup holds and the reds, skills and landed verbs are native (src/fleet/src/bench/native/reds, P247); these are what fleet-triage, chain and review call, one-line wrappers until they are ported (P23).
# routes_store <op> ... -> that routes op, given the settings it reads (the key EREs' one home is lib/board-keys.sh)
routes_store() { local op=$1; shift; bench_store "$op" --routes "$TRIAGE_ROUTES" --watches "$TRIAGE_WATCHES" --state "$TRIAGE_WATCH_STATE" --skills "$BENCH_SKILLS_DIR" --system-skills "$TRIAGE_SYSTEM_SKILLS" --alert-watch "$TRIAGE_ALERT_WATCH" --notes "$BENCH_NOTES_CMD" --key-ere "$WATCH_KEY_ERE" --reserved-ere "$WATCH_ROW_RESERVED_ERE" "$@"; }
# watch_fault <watch> -> the fault its evidence names, by its manifest's `fault:` ERE, no newline
watch_fault() { routes_store watch-fault "$1"; }
# triage_route <rows> -> key, text, priority, route, cause, item tags, a row each
triage_route() { routes_store triage-route <<<"$1"; }
# triage_coverage [--count] -> each unresolved watch, runner or owned:<row> route, one a line (--count: routes_unresolved=N); a failed read is a line too, so it cannot read as clean
triage_coverage() { routes_store triage-coverage --agents "$LEDGER_CONF_DIR" --skill-cmd "$BENCH_SKILL_CMD" "$@" || { [ "${1:-}" = --count ] && echo "routes_unresolved=?" || echo "routes: the coverage read failed"; }; }
# watch_since <watch> -> the epoch its .since holds; nothing when missing or no number, rc 1 when unreadable
watch_since() { bench_store triage-watch-since --watch-state "$TRIAGE_WATCH_STATE" --watch "$1"; }
# reds_spent -> the reds_spent KPI line: the count of TRIAGE_SPENT_FILE, ? when no triage pass wrote it in TRIAGE_SPENT_STALE_MIN
reds_spent() { bench_store reds-spent --file "$TRIAGE_SPENT_FILE" --stale-min "$TRIAGE_SPENT_STALE_MIN"; }
# failed_units -> "<unit> TAB <Result> TAB <LoadState> TAB <Transient>" for each failed user unit; rc 1 when systemctl cannot list them
failed_units() { bench_store failed-units; }
# triage_rows -> the runner, failed-unit (less TRIAGE_GONE's) and watch rows: key, text and priority
triage_rows() { TRIAGE_GONE=${TRIAGE_GONE:-} bench_store triage-rows; }
# log_lines and triage_log_rows -> the error lines of the runs of the last TRIAGE_LOG_HOURS and their rows; in a triage pass (TRIAGE_LOG_READ set) from its one read, TRIAGE_LOG_LINES
log_lines() { bench_store log-lines ${TRIAGE_LOG_READ:+--read "$TRIAGE_LOG_READ"} <<<"${TRIAGE_LOG_LINES:-}"; }
triage_log_rows() { bench_store log-rows ${TRIAGE_LOG_READ:+--read "$TRIAGE_LOG_READ"} <<<"${TRIAGE_LOG_LINES:-}"; }
# bench_red_items <epoch> -> the cc:red_now items red now and TRIAGE_WATCH_AFTER ago; rc 1 when unread
bench_red_items() { bench_store red-items --now "$1"; }
# triage_red_rows [keep] -> a row for each red item with no state on this machine; keep rewrites TRIAGE_RED_SINCE_FILE; in a triage pass (TRIAGE_RED_READ set) from TRIAGE_RED_ITEMS
triage_red_rows() { bench_store red-rows ${1:+--keep} ${TRIAGE_RED_READ:+--read "$TRIAGE_RED_READ"} <<<"${TRIAGE_RED_ITEMS:-}"; }
# reds_items <now> -> the queue items of the last REDS_DAYS as one array; rc 1 when unreadable
reds_items() { bench_store reds-queue --now "$1" --read-cache "${BENCH_READ_CACHE:-}" --share "${BENCH_QUEUE_SINCE:-}"; }
# hold_reds <now> <items array> -> a hold record a line for each red now that counts against a cleanup merge; rc 1 on a partial read
hold_reds() { bench_store hold-reds --now "$1" <<<"$2"; }
# watch_keys <state> -> the row key of every watch in that Sentinel state, one a line
watch_keys() { bench_store watch-keys -- "$1"; }
# triage_alerts -> "<name> TAB <id> TAB <firing epoch>" for each alert the aggregate watch lists at TRIP
triage_alerts() { bench_store triage-alerts; }
# alerts_held <now> [keep] -> the check(alert) row keys no pass may close yet, a lone * for all of them; keep rewrites TRIAGE_ALERT_SEEN_FILE; rc 1 when it cannot tell
alerts_held() { bench_store alerts-held --watches "$TRIAGE_WATCHES" --now "$1" ${2:+--keep}; }
# alert_trip <row key> -> the epoch a check(alert) row's alert first fired; nothing for any other row
alert_trip() { bench_store alert-trip -- "$1"; }
# runner_verdicts <state dir> -> "<name> TAB <verdict>" for each scheduled runner whose verdict is current
runner_verdicts() { bench_store runner-verdicts -- "$1"; }
# reds_counts <now> -> the reds_unfixed and red_fix_min_p50 KPI lines
reds_counts() { bench_store reds-counts --now "$1" --read-cache "${BENCH_READ_CACHE:-}" --share "${BENCH_QUEUE_SINCE:-}"; }
# epics_read <now> [--idle | --text | --count | --reds BOUND]: the epics doc, as fleet-bench epics reads it (epics_run.rs); rc 1 when a read failed
epics_read() { bench_store epics-read --now "$1" --read-cache "${BENCH_READ_CACHE:-}" --share "${BENCH_QUEUE_SINCE:-}" "${@:2}"; }

# usage: the verb list at the top of this file, through the line before its State note
usage() { awk 'NR > 1 { if (/^# State is/) exit; print }' "$0"; }

main() {
  case "${1:-}" in
    sample) cmd_sample ;;
    eta) shift; cmd_eta "$@" ;;
    report) cmd_report ;;
    accuracy) shift; cmd_accuracy "$@" ;;
    headline) cmd_headline ;;
    scorecard) cmd_scorecard ;;
    sessions) shift; cmd_sessions "$@" ;;
    stats) shift; bench_stats "$@" ;;
    asks) shift; cmd_asks "$@" ;;
    ledger) shift; kept ledger "$@" ;;
    rules) shift; kept rules "$@" ;;
    kept-step) kept_step ;;
    gates) shift; cmd_gates "$@" ;;
    kpi) shift; kept kpi "$@" ;;
    chain) shift; cmd_chain "$@" ;;
    prio-defaults) shift; cmd_prio_defaults "$@" ;;
    board) shift; cmd_board "$@" ;;
    pipeline) shift; cmd_pipeline "$@" ;;
    bottleneck) shift; cmd_bottleneck "$@" ;;
    effect) shift; cmd_effect "$@" ;;
    room) intake_room ;;
    models) shift; cmd_models "$@" ;;
    -h | --help) usage ;;
    *) usage >&2; return 2 ;;
  esac
}
