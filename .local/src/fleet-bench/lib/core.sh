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
# the KPIs took it four times (ar-4590).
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
# BENCH_DONE_ITEMS_CMD, BENCH_ALL_ITEMS_CMD, TRIAGE_ITEMS_CMD and PLAN_QUEUE_CMD. Inside a chain count (BENCH_QUEUE_SINCE, a
# day, set by chain_share under with_reads) a view of `--state S [--since D] [--brief]` with D at or after that day is cut
# from one `--state all --since BENCH_QUEUE_SINCE` listing read through bench_read, by list_files' rule: a live item by its
# state, a done one by the day directory it finished in, today's with no --since. A --brief view keeps the whole task, a
# superset no done reader reads (ar-9435). A cut view keeps the listing's order, not agent-queue's ORDER for those states (done
# items share its class-mix interleave): no chain counter reads an item's place, only sets and counts. A --keys read (a month of headers), --date or an older day lists on its own:
# one 28-day full listing is 14.6 CPU-s, more than the seven listings it would replace, 17 CPU-s (ar-9440).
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
    active) states="waiting review running queued" ;;
    all) states="waiting review running queued done" ;;
    queued | running | waiting | review | done) states=$state ;;
    *) states="" ;;
  esac
  if [ $# -gt 0 ] || [ -z "$states" ] || { [ -n "$since" ] && { [[ ! "$since" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || [[ "$since" < "$share" ]]; }; }; then
    agent-queue list --json --cached "${args[@]}"; return
  fi
  out=$(bench_read agent-queue list --json --cached --state all --since "$share") || return
  # a done item with no file says the listing changed shape: fail the read rather than count it in no window
  jq -c --arg st " $states " --arg since "${since:-$(date +%F)}" '
    .state as $s | select(if $s == "done" then ($st | contains(" done ")) and ((.file // error("queue_view: a done item with no file") | split("/"))[-2] >= $since)
      else $st | contains(" \($s) ") end)' <<<"$out"
}

# chain_share <now> <counter> [<args>...] -> the counter run with every queue_view cut from one listing: back to the oldest
# day a chain count reads but lead_time_json's --keys read, the reds (REDS_DAYS) or the done links (CHAIN_DAYS + 1). A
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
# escape facts as session-outcomes recorded them: reverted (so_pr_index), fixed (rework.verified: a later fix
# that rewrote its lines and names it), state (MERGED is a PR those facts were read for) and final (the row's,
# read once the session was SO_FINAL_DAYS old, so past the window a revert is looked for in). A field only one
# other reader needs is that reader's own keep: carried here, activity alone added 64 MB to the models slurp (ar-8478).
outcomes_latest() {
  outcomes_newest "" '{session_id, harness, cost_usd, cost_by_model, models, class, system,
    prs: ((.final == true) as $f | .prs // [] | map({repo, number, state, final: $f, reverted: (.reverted == true), fixed: (.rework.verified == true)}))}'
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

# commit_paths <owner/repo> <merge sha> -> what the merge changed: the merge commit, not
# pulls/N/files, which is a 422 on a diff too big to generate (#1403, 2.7M lines), nor `pr view
# --json files`, which stops at 100. A squash holds the whole PR; a multi-commit rebase merge would
# list its last commit only, and main has none.
commit_paths() {
  gh api --paginate "repos/$1/commits/$2?per_page=100" --jq '.files[].filename'
}

# runner_off <conf> -> succeeds when the runner is switched off: its conf's ENABLED=no, or a live
# override of runner.<name>.ENABLED (the settings registry), as `agentctl enabled` reads it.
runner_off() {
  # shellcheck source=../../../lib/settings.sh
  declare -F settings_runner_enabled >/dev/null || . "$(dirname "${BASH_SOURCE[0]}")/../../../lib/settings.sh"
  [ "$(settings_runner_enabled "$(basename "$1" .conf)" "$1")" = no ]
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

# kpi_lines -> the bars of KPI_THRESHOLDS as name=value lines, each under its live kpi.<name> setting (settings_kpi_lines): the one
# reading of them; nothing for an unreadable file, so a caller keeps its no-bars path
kpi_lines() { settings_kpi_lines "$KPI_THRESHOLDS"; }

# kv_json -> key=value lines on stdin as one object; a value that is not a number is null
kv_json() { jq -Rn '[inputs | select(length > 0) | split("=") | {key: .[0], value: (.[1] | tonumber? // null)}] | from_entries'; }

# kpi_limits -> the bars as one object (kpi_lines | kv_json), {} when KPI_THRESHOLDS is unreadable: what each store op's --limits reads
kpi_limits() { if [ -r "$KPI_THRESHOLDS" ]; then kpi_lines | kv_json; else echo '{}'; fi; }

effect_lines() { cat "$EFFECT" 2>/dev/null || true; }

# prom_match_rows -> cc:pool_match_{slots,busy,runners} per pool and cc:pool_match_labels "<pool>/<label sets>":
# the slots that can take the jobs the pool has long waited on. A job runs only on a runner holding all
# its labels (GitHub compares them without case), so a pool's total busy/slots says nothing about a
# job that fits two of its ten runners (2026-11-05: razer-laptop-unity-pool-1/2 were the only ones that
# matched while mac-studio slots sat idle). The join is hub_core::ci, the one copy the hub and agent-web
# draw too; this only asks it. Empty when nothing waits long or it is unread: the rule then falls back
# to the pool's own totals. It reads Prometheus now, which is the newest sample the one reader of this asks for.
# A failed ask is the row cc:pool_match_unread, so the finding says its match is unread instead of
# reading as one that matched nothing (2026-11-25: hub ci failed while Prometheus restarted, ar-4653).
prom_match_rows() {
  local out
  out=$($BENCH_CI_MATCH_CMD "$(finding_limits | jq -r .finding_pool_wait_s)" 2>/dev/null) || { printf 'cc:pool_match_unread\t-\t1\n'; return 0; }
  [ -z "$out" ] || printf '%s\n' "$out"
}

# prom_rows <epoch> [match] -> metric, label, value (tab-separated) at that moment; rc 1 when unreadable.
# "match" adds the cc:pool_match_* rows, which only the newest sample of a finding reads.
# BENCH_PROM_TSV is a recorded series (metric, label, epoch, value), so a replay needs no server.
prom_rows() {
  local t="$1" out
  if [ -n "${BENCH_PROM_TSV:-}" ]; then
    out=$(awk -F'\t' -v t="$t" -v old="$FINDING_SAMPLE_S" '$3 <= t && $3 > t - old { v[$1 "\t" $2] = $4 }
      END { for (k in v) print k "\t" v[k] }' "$BENCH_PROM_TSV")
  else
    out=$(prom_q "{__name__=~\"$FINDING_METRICS\"}" "$t" | jq -r '.data.result[]
      | [.metric.__name__, (.metric.host // .metric.pool // "-"), (.value[1] | tonumber)] | @tsv') || return 1
    # Which repos' jobs wait in each pool, as "<pool>/<repo>": a starved pool holds only the work
    # that feeds it. Unread, a starved pool names no repos, and whoever reads it must assume all.
    out+=$'\n'$(prom_q "count by (pool, repo) ($W (github_actions_job_waiting{stuck!=\"true\"}))" "$t" |
      jq -r '.data.result[] | select(.metric.pool and .metric.repo) | ["cc:pool_waiting_repo", "\(.metric.pool)/\(.metric.repo)", (.value[1] | tonumber)] | @tsv' 2>/dev/null)
    [ -n "${2:-}" ] && out+=$'\n'$(prom_match_rows)
    out=$(grep . <<<"$out")
  fi
  [ -n "$out" ] && printf '%s\n' "$out"
}

# prom_snapshot <epoch> [match] -> {metric: {label: value}}; rc 1 when unreadable
prom_snapshot() {
  local rows
  rows=$(prom_rows "$@") || return 1
  jq -Rn 'reduce (inputs | split("\t")) as $r ({}; .[$r[0]][$r[1]] = ($r[2] | tonumber))' <<<"$rows"
}

# merge_rows <until> [since] -> project, merge epoch (tab-separated) for each project sampled in that
# time, default 24h. A project whose merges cannot be read prints "!project": no repo in the map, or a
# failed fetch, whose old refs would otherwise read as no merges. A name the map lacks is an app inside
# a repo (project-name.sh resolves a bnb-platform worktree to its app) or a progress line written before
# rows carried their project, a worktree's `<repo>-<slug>`: the longest spelling in the name index
# (project_index_json) it starts with names it, and its merges count under that name.
merge_rows() {
  local until="$1" since="${2:-$(($1 - 86400))}" p path ref
  if [ -n "${BENCH_MERGES_TSV:-}" ]; then cat "$BENCH_MERGES_TSV"; return; fi
  has_progress || return 0
  [ -r "$BENCH_PROJECT_MAP" ] || { echo '!project-map'; return 0; }
  while read -r p path; do
    [ -n "$path" ] || { printf '!%s\n' "$p"; continue; }
    ref=$(merge_proof_ref "$path") || ref=origin/main
    if ! timeout 30 git -C "$path" fetch -q "${ref%%/*}" "${ref#*/}" 2>/dev/null; then printf '!%s\n' "$p"; continue; fi
    git -C "$path" log "$ref" --first-parent --since="$since" --until="$until" --format=%ct | sed "s/^/$p\t/"
  # bounded: a number, flag or timestamp; one entry per canonical project
  done < <(jq -rn --argjson since "$since" --slurpfile m "$BENCH_PROJECT_MAP" \
      --argjson idx "$(PROJECT_MAP_FILE="$BENCH_PROJECT_MAP" project_index_json)" '
    ($m[0].paths | to_entries | map({key: .value, value: .key}) | from_entries) as $path
    | [$idx | to_entries[] | {b: .key, p: ($path[.value] // "")} | select(.b != "" and .p != "")] as $bases
    | [inputs | select(.epoch >= $since) | .project | select(. != "")] | unique
    | [.[] | . as $n | ($path[$idx[$n | ascii_downcase] // $n] // "") as $direct
       | if $direct != "" then "\($n) \($direct)"
         else ([$bases[] | select(.b as $b | $n | ascii_downcase | startswith($b + "-"))] | max_by(.b | length)) as $hit
           | if $hit then "\($hit.b) \($hit.p)" else "\($n) " end end] | unique[]' <(progress_cat))
}

# throughput_epoch <text> -> an epoch, from an epoch or anything `date -d` reads
throughput_epoch() { [[ "$1" =~ ^[0-9]+$ ]] && printf '%s' "$1" || date -d "$1" +%s; }

# canary_task_file <id> -> the file of task <id>: the hand-made one in BENCH_CANARY_DIR first, else the harvested one
canary_task_file() {
  local d
  for d in "$BENCH_CANARY_DIR" ${BENCH_CANARY_HARVEST_DIR:+"$BENCH_CANARY_HARVEST_DIR"}; do
    [ -f "$d/$1.json" ] && { printf '%s\n' "$d/$1.json"; return 0; }
  done
  return 1
}

# canary_tasks [id...] -> one compact task a line, by id; every listed id must exist. The set is the hand-made
# tasks in BENCH_CANARY_DIR and the harvested ones in BENCH_CANARY_HARVEST_DIR (canary harvest); an id names the hand-made one first.
canary_tasks() {
  local f id d
  local -a dirs=("$BENCH_CANARY_DIR") files=()
  [ ! -d "${BENCH_CANARY_HARVEST_DIR:-}" ] || dirs+=("$BENCH_CANARY_HARVEST_DIR")
  if [ $# -eq 0 ]; then
    for d in "${dirs[@]}"; do compgen -G "$d/*.json" >/dev/null && files+=("$d"/*.json); done
  else
    for id in "$@"; do
      f=$(canary_task_file "$id") || { say "canary: no task $id in ${dirs[*]}"; return 2; }
      files+=("$f")
    done
  fi
  for f in ${files[@]+"${files[@]}"}; do
    jq -ce 'select((.id | strings) and (.project | strings) and (.base | strings)
                   and ((.merge | type == "string") or ((.oracle.script | type == "string") and (.oracle.answer.script | type == "string") and (.oracle.answer.cmd | type == "array")))
                   and (.task | strings) and (.pts | numbers and . >= 1 and . == floor)
                   and (.oracle.paths | arrays) and (.oracle.cmd | arrays))' "$f" 2>/dev/null ||
      { say "canary: $f is not a task (id, project, base, merge or oracle.script with oracle.answer, task, pts, oracle.paths, oracle.cmd)"; return 2; }
  done
}

canary_week() { date -d "@$(now)" +%Gw%V; }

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
    review) shift; cmd_review "$@" ;;
    sections) shift; cmd_sections "$@" ;;
    asks) shift; cmd_asks "$@" ;;
    ledger) shift; kept ledger "$@" ;;
    rules) shift; kept rules "$@" ;;
    kept-step) kept_step ;;
    gates) shift; cmd_gates "$@" ;;
    kpi) shift; kept kpi "$@" ;;
    chain) shift; cmd_chain "$@" ;;
    prio-defaults) shift; cmd_prio_defaults "$@" ;;
    inflow) shift; cmd_inflow "$@" ;;
    board) shift; cmd_board "$@" ;;
    churn) shift; cmd_churn "$@" ;;
    startup) shift; cmd_startup "$@" ;;
    pipeline) shift; cmd_pipeline "$@" ;;
    bottleneck) shift; cmd_bottleneck "$@" ;;
    prs) shift; cmd_prs "$@" ;;
    effect) shift; cmd_effect "$@" ;;
    canary) shift; cmd_canary "$@" ;;
    room) intake_room ;;
    health) shift; cmd_health "$@" ;;
    reds) shift; cmd_reds "$@" ;;
    findings) shift; cmd_findings "$@" ;;
    respond) shift; cmd_respond "$@" ;;
    loop) shift; cmd_loop "$@" ;;
    throughput) shift; if [ "${1:-}" = --check ]; then shift; throughput_check "$@"; else cmd_throughput "$@"; fi ;;
    waits) shift; cmd_waits "$@" ;;
    flow) shift; cmd_flow "$@" ;;
    forecast) shift; cmd_forecast "$@" ;;
    epics) shift; cmd_epics "$@" ;;
    vs) shift; cmd_vs "$@" ;;
    queue) shift; cmd_queue "$@" ;;
    requests) shift; cmd_requests "$@" ;;
    models) shift; cmd_models "$@" ;;
    skills) shift; cmd_skills "$@" ;;
    landed) shift; cmd_landed "$@" ;;
    sources) shift; cmd_sources "$@" ;;
    sizes) shift; cmd_sizes "$@" ;;
    -h | --help) usage ;;
    *) usage >&2; return 2 ;;
  esac
}
