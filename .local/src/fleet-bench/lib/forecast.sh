# shellcheck shell=bash
# fleet-bench lib/forecast.sh: Throughput and completion forecasts: the throughput, forecast, vs, flow and epics subcommands, plus the epic scores the sampler records.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# The before and after any slot, hold or pace change has to state: load and idle are proxies, and the
# outcome is merges per hour and queue wait (dotfiles lessons, 2026-10-30).
cmd_throughput() {
  local from='' to='' snap='null' merges queue='' at=now check=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --from) from=$(throughput_epoch "${2:-}") || return 2; shift 2 ;;
      --to) to=$(throughput_epoch "${2:-}") || return 2; at=''; shift 2 ;;
      --check) check=1; shift ;;
      *) say "usage: fleet-bench throughput [--from T] [--to T] | --check [--to T]"; return 2 ;;
    esac
  done
  [ -n "$to" ] || to=$(now)
  if [ "$check" = 1 ]; then
    [ -z "$from" ] || { say "usage: fleet-bench throughput [--from T] [--to T] | --check [--to T]"; return 2; }
    throughput_check "$to"; return
  fi
  [ -n "$from" ] || from=$((to - 7200))
  [ "$to" -gt "$from" ] || { say "--to must be after --from"; return 2; }
  snap=$(prom_snapshot "$to") || snap='null'
  merges=$(merge_rows "$to" "$from")
  # The exporter's own quantiles over the jobs finished in 24h, GitHub's runners' as pool github-hosted (POOL_HOSTED); a fixture has none.
  [ -n "${BENCH_PROM_TSV:-}" ] || queue=$(prom_q "label_replace(github_job_queue_seconds, $POOL_HOSTED)" "$to" | jq -r '.data.result[] | [.metric.pool, .metric.quantile, .value[1]] | @tsv')
  # Merges and the snapshot grow with the window and the fleet, so they go by file, never --arg (128 KB each).
  # bounded: a number, flag or timestamp
  jq -rn --slurpfile a <(printf '%s\n' "$from") --slurpfile b <(printf '%s\n' "$to") --slurpfile sf <(printf '%s\n' "$snap") --rawfile m <(printf '%s\n' "$merges") \
      --arg q "$queue" --arg at "$at" --argjson rdead "$([ -f "$BENCH_RUNS_TSV" ] && [ -r "$BENCH_RUNS_TSV" ] && echo false || echo true)" \
      --rawfile r <(runs_between "$from" "$to") "$JQ_LIB"'
    $sf[0] as $s | (($b[0] - $a[0]) / 3600) as $h | (if $at == "" then "at \($b[0] | hm)" else $at end) as $at
    | ($q | split("\n") | map(select(. != "") | split("\t")) | reduce .[] as $x ({}; .[$x[0]][$x[1]] = ($x[2] | tonumber))) as $wait
    # A pool line for every pool the cc:pool_* rules name: one with slots, one with jobs waiting or running
    # now, or one that ran jobs in 24h. The hosted pool has no slot row, so reading slots alone left its live
    # waiting count off the report beside a 24h p50 of 0m (ar-5963). "now" is live; "(24h)" is the exporter
    # quantile over finished jobs, a different window, so a 0m p50 beside jobs waiting now is no contradiction.
    # With --to, the snapshot is of that moment, so it reads "at <time>" instead of "now".
    | ([($s // {}) | (.["cc:pool_slots"] // {} | to_entries[] | select(.value > 0) | .key),
        ((.["cc:pool_waiting"], .["cc:pool_busy"]) // {} | to_entries[] | select(.value > 0) | .key),
        (.["cc:pool_done_24h"] // {} | to_entries[] | select(.value > 0) | .key)] | unique) as $pools
    | ($r | run_rows) as $runs
    | ($runs | map(select(.res != "pass"))) as $bad
    | "window: \($a[0] | hm) -> \($b[0] | hm) (\($h | round1)h)",
      # a host with no run ledger (no playground runs there) is unread, never zero failed runs
      (if $rdead then "local runs unread: the run ledger is missing on this host"
       elif ($runs | length) == 0 then "local runs: none recorded"
       else "local runs: \($runs | length / $h | round1)/h, \($bad | length * 100 / ($runs | length) | round)% not passed, editor \(($runs | map(.s) | add) / 3600 | round1)h, of which on runs not passed \((($bad | map(.s) | add) // 0) / 3600 | round1)h" end),
      ($m | split("\n") | map(select(. != "") | split("\t"))
       | (map(select(.[0] | startswith("!")) | .[0][1:]) | unique) as $unread
       | (map(select((.[0] | startswith("!") | not) and (.[1] | tonumber) > $a[0] and (.[1] | tonumber) <= $b[0])) | group_by(.[0])
          | if length > 0 then "merges/h: " + (map("\(.[0][0]) \(length / $h | round1)") | join(", "))
            elif ($unread | length) > 0 then "merges: none in the repos read"
            else "merges: none" end),
         # a project with no repo in the map, or no clone here that fetches, is unread, never counted as no merges
         (if $unread == ["project-map"] then "merges unread: the project map is unreadable"
          elif ($unread | length) > 0 then "merges unread (no mapped repo, or no clone here that fetches): \($unread | join(", "))"
          else empty end)),
      (if $s == null then "pool and hosts: prometheus unreadable"
       else ($pools[] | . as $p
             | "pool \($p): \($at) \($s["cc:pool_waiting"][$p] // 0) waiting"
               + (if (($s["cc:pool_slots"][$p] // 0) > 0) or ($s["cc:pool_busy"] // {} | has($p)) then ", \($s["cc:pool_busy"][$p] // 0) running" else "" end)
               + (if $s["cc:pool_oldest_wait_seconds"][$p] then ", oldest \($s["cc:pool_oldest_wait_seconds"][$p] | dur)" else "" end)
               + (if $wait[$p]["0.5"] != null and $wait[$p]["0.9"] != null then "; finished jobs waited p50 \($wait[$p]["0.5"] | dur), p90 \($wait[$p]["0.9"] | dur) (24h)" else "" end)),
            "hosts, load per core: " + ($s["cc:host_load1"] // {} | to_entries | map(select(($s["cc:host_cores"][.key] // 0) > 0) | {k: .key, v: (.value / $s["cc:host_cores"][.key])})
               | map(select(.v >= 0.5)) | sort_by(-.v) | if length == 0 then "all under 0.5x" else map("\(.k) \(.v | round1)x") | join(", ") end)
       end),
      # A wait the exporter reports with no pool line of its own: a subset by a shard label (unity-gate,
      # unity-full), which no cc:pool_* rule names. It is its own query, so with the snapshot unreadable
      # every pool prints here. unity-queue-wait reads the gate one (ar-3437).
      ($wait | keys[] | . as $p | select(($pools | index($p) | not) and $wait[$p]["0.5"] != null and $wait[$p]["0.9"] != null)
       | "wait \($p): finished jobs waited p50 \($wait[$p]["0.5"] | dur), p90 \($wait[$p]["0.9"] | dur) (24h)")'
}

# throughput_check <to epoch> -> one line on the queue items that closed ok in the 24h to <to>, rc 1 under
# finished_items_day_min in KPI_THRESHOLDS, rc 2 when the done items or that bound are unreadable: the probe of the
# Sentinel watch fleet-throughput.
# A close is a done item, not a job, with status ok: a cancel sweep or a run of failures is not finished work. Start
# failures per hour page through queue-starved (fleet-dispatch starts_failing); this reads what finishes. Why:
# finished items fell 604 -> 290 -> 84 a day over 2026-12-11..13 while starts still went, and nothing paged for 42 h (ar-10067).
throughput_check() {
  local items n min
  min=$(bottleneck_bound finished_items_day_min) || { echo "unreadable: no finished_items_day_min in $KPI_THRESHOLDS"; return 2; }
  # the day directories go by finish day: two days back covers the 24h in any zone
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --keys "$DONE_KEYS_FINISHED" --since "$(date -d "@$(( $1 - 2 * 86400 ))" +%F)" 2>/dev/null) ||
    { echo "unreadable: the agent queue's done items (agent-queue list --state done)"; return 2; }
  # bounded: a number; the items go by stdin
  n=$(jq -n --argjson t "$1" "$JQ_LIB"'[inputs | select(.status == "ok" and (.mode // "") != "job")
    | (.finished | epoch) | select(. != null and . > $t - 86400 and . <= $t)] | length' <<<"$items") ||
    { echo "unreadable: the agent queue's done items do not parse"; return 2; }
  # bounded: a count and a number
  if jq -en --argjson n "$n" --argjson m "$min" '$n < $m' >/dev/null; then
    echo "finished $n queue items ok in the 24h to $(date -d "@$1" '+%Y-%m-%d %H:%M'), under the bar of $min (finished_items_day_min)"
    return 1
  fi
  echo "finished $n queue items ok in the 24h to $(date -d "@$1" '+%Y-%m-%d %H:%M'), at or over the bar of $min"
}

# How long a burst's jobs waited for a runner, per run and runner kind: the measure a shard, picker or
# capacity change is judged by (ci.md "Queue waits"). A job's wait is created_at to started_at, counted
# for a job a runner took (runner_name set); one no runner has taken yet waits until --to and counts as
# `still queued`, and one cancelled before any runner took it is `unrun`. The jobs come from the job archive
# and the branch from the run ledger, each through its one reader; a Forgejo run is skipped, as its jobs
# never name a runner. Why: three checks (ar-8305, ar-8455, ar-8890) rebuilt this by hand over jobs.jsonl.
cmd_waits() {
  local repo="$BENCH_WAITS_REPO" job="$BENCH_WAITS_JOB" from='' to='' json=0 since jobs runs
  local usage='usage: fleet-bench waits [--repo R] [--job PREFIX] [--from T] [--to T] [--json]'
  while [ $# -gt 0 ]; do
    case "$1" in
      --repo|--job|--from|--to) [ -n "${2:-}" ] || { say "$usage"; return 2; } ;;&
      --repo) repo=$2; shift 2 ;;
      --job) job=$2; shift 2 ;;
      --from) from=$(throughput_epoch "$2") || return 2; shift 2 ;;
      --to) to=$(throughput_epoch "$2") || return 2; shift 2 ;;
      --json) json=1; shift ;;
      *) say "$usage"; return 2 ;;
    esac
  done
  [ -n "$to" ] || to=$(now)
  [ -n "$from" ] || from=$((to - 7200))
  [ "$to" -gt "$from" ] || { say "--to must be after --from"; return 2; }
  since=$(date -u -d "@$from" +%Y-%m-%dT%H:%M:%SZ)
  jobs=$($BENCH_JOBS_CMD "$repo" --since "$since") || { say "waits: the job archive is unreadable for $repo"; return 1; }
  runs=$($BENCH_CI_RUNS_CMD "$repo" --since "$since") \
    || { runs='[]'; say "waits: the run ledger is unreadable for $repo, so every branch reads -"; }
  # bounded: an epoch and a 0/1 flag; the records go by file
  jq -rn --argjson to "$to" --arg job "$job" --argjson json "$json" --arg repo "$repo" \
      --slurpfile j <(printf '%s\n' "$jobs") --slurpfile r <(printf '%s\n' "$runs") "$JQ_LIB"'
    (($r[0] // []) | map({key: "\(.id)", value: .branch}) | from_entries) as $br
    | ($j[0] // []) as $all | ([$all[] | select((.forge // "github") != "github")] | length) as $other
    | [$all[] | select((.forge // "github") == "github" and (.created_at | epoch) <= $to)
       | [(.jobs // [])[] | select(.name | startswith($job))] as $js | select($js | length > 0)
       | {run: .run_id, attempt, created: .created_at, branch: ($br["\(.run_id)"] // "-"),
          kinds: ($js | group_by(.kind) | map({key: .[0].kind, value: {
            n: map(select(.runner_name != null)) | length,
            queued: map(select(.runner_name == null and .conclusion == null)) | length,
            unrun: map(select(.runner_name == null and .conclusion == "cancelled")) | length,
            max: (map(select(.runner_name != null and .started_at != null) | (.started_at | epoch) - (.created_at | epoch))
                  + map(select(.runner_name == null and .conclusion == null) | $to - (.created_at | epoch))
                  | map(select(. >= 0)) | max)}}) | from_entries)}] as $rows
    | ([$rows[].kinds | keys[]] | unique | map(. as $k | {key: $k, value: ([$rows[].kinds[$k] | select(. != null)] as $ks
        | {runs: ($ks | length), median: ($ks | map(.max // empty) | median), max: ($ks | map(.max // empty) | max),
           unrun: ($ks | map(.unrun) | add), queued: ($ks | map(.queued) | add)})}) | from_entries) as $sum
    | def tail: (if .unrun > 0 then ", \(.unrun) unrun" else "" end) + (if .queued > 0 then ", \(.queued) still queued" else "" end);
      if $json == 1 then {repo: $repo, job: $job, skipped: $other, runs: $rows, kinds: $sum} | tojson
      else "\($repo), jobs \"\($job)*\", \($rows | length) runs"
          + (if $other > 0 then ", \($other) Forgejo runs skipped (their jobs carry no runner)" else "" end),
        ($rows[] | "\(.run)\(if (.attempt // 1) > 1 then "/\(.attempt)" else "" end) \(.created) \(.branch): "
          + (.kinds | to_entries | map("\(.key) \(.value.n) max \(.value.max // "-") s" + (.value | tail)) | join("; "))),
        ($sum | to_entries[] | "\(.key): \(.value.runs) runs, longest wait per run median \(.value.median // "-") s, max \(.value.max // "-") s" + (.value | tail))
      end'
}

# queue_slots -> how many sessions fleet-dispatch keeps live: BENCH_QUEUE_SLOTS, else the pace target its
# last pass published (stats room_max_live, the `target` of `headroom --json`: what the Claude accounts
# carry: the live count plus their spare). Unreadable or stale (stats drops it after 45 min)
# fails. One source, read, never restated. A failed stats read is kept for the read scope (--once):
# epics runs this twice, and the second run would pay the failure again (ar-9142).
queue_slots() {
  local n="${BENCH_QUEUE_SLOTS:-}"
  # a failed read gives no count, even when it printed one before it died (the timeout)
  [ -n "$n" ] || { n=$(bench_read --once $BENCH_DISPATCH_STATS_CMD 2>/dev/null) && n=$(jq -r '.room_max_live // empty' <<<"$n" 2>/dev/null); } || return 1
  [[ "$n" =~ ^[0-9]+$ ]] && [ "$n" -gt 0 ] && printf '%s' "$n"
}

# progress_pace -> the progress rows that moved a session's (phases_done, phases_total), in file order:
# the first row of each session and plan, then each row whose pair differs from the one before it. The
# pace medians (`fleet-bench store forecast` and `eta`: sample.rs phase_minutes) and the phases a plan has (ppp) read only those moves, so they read the
# 13k rows that carry them, not all 170k (grouping those was 4s of the forecast, ar-1737). awk reads
# the sampler's own compact jq -c rows by index(), no regex (0.3s; four match() calls were 2.5s), and
# the plan key is the rest of the row from "plan_file" on, so a row it cannot split is kept whole and
# a changed trailing field only keeps an extra row: a format change costs time, never a count. It reads
# file order, which the sampler's appends keep equal to epoch order per session.
progress_pace() {
  has_progress || return 0
  # a sealed segment never changes (progress.sh), so its compaction is made once and kept: the 127 MB of history was
  # 0.85 s of awk on every epics read, the most of any section (ar-9942). The second pass drops the repeats a
  # segment boundary leaves, so the rows are the ones one pass over the whole log gives. A failed write is a read
  # with no cache, never a wrong row. The temp name carries $BASHPID, not $$: two sections of one run share $$ and
  # would write one file.
  local LC_COLLATE=C cache="${BENCH_PACE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/fleet-bench/pace}" f c sz
  mkdir -p -- "$cache" 2>/dev/null || cache=
  (
    flock -s 7 || true
    for f in "$PROGRESS_SEALED"/*.jsonl; do
      [ -f "$f" ] || continue
      sz=$(stat -c %s -- "$f")
      c=$cache/${f##*/}.$sz
      if [ -n "$cache" ] && [ -e "$c" ]; then cat -- "$c"
      elif [ -n "$cache" ] && pace_compact 2>/dev/null <"$f" >"$c.$BASHPID" && mv -f -- "$c.$BASHPID" "$c" 2>/dev/null; then cat -- "$c"
      else rm -f -- "${c:+$c.$BASHPID}"; pace_compact <"$f"; fi
    done
    [ ! -f "$PROGRESS" ] || cat -- "$PROGRESS"
  ) 7>>"$PROGRESS_LOCK" | pace_compact
}

# pace_compact: progress rows on stdin -> the rows that moved a session's (phases_done, phases_total), as progress_pace
pace_compact() {
  LC_ALL=C awk '
    function after(m,   i) { i = index($0, m); return i ? substr($0, i + length(m)) : "" }
    function head(x,   i) { i = index(x, ","); return i ? substr(x, 1, i - 1) : "" }
    { s = head(after("\"session_id\":")); d = head(after("\"phases_done\":")); t = head(after("\"phases_total\":")); p = after("\"plan_file\":")
      if (s == "" || d == "" || t == "" || p == "") { print; next }
      k = s SUBSEP p; v = d SUBSEP t
      if (!(k in last) || last[k] != v) { last[k] = v; print } }'
}

# live_open_phases -> {<session id>: [its plan's open phase names]} for the live sessions on stdin (live_now): the
# forecast's names. A fork per session's plan, 0.8 s on hp-victus, so epics_json warms it beside the items read
# its forecast waits on (ar-8853); bench_read keys it by name alone, as the live sessions are one read a run.
live_open_phases() {
  jq -r '[.session_id, .plan_file // ""] | @tsv' | while IFS=$'\t' read -r sid pf; do
      [ -n "$pf" ] && printf '{"%s":%s}\n' "$sid" "$(plan_session_phases "$pf" | jq -c 'map(select(.state == "open") | .name)')"
    done | jq -cs 'add // {}'
}

# forecast_json <now> [queue json lines] [items json lines|"-"|"!"] [items] -> one object: the schedule of
# every open phase, the fleet's all-done-by at both ends of the band, the drain against the
# last window's flow, the board rows behind the live work, and the agent queue's items placed
# on the dispatcher's slots ("!" when the queue could not be read, null in .items; "-" reads the
# open items of the whole queue here, beside the store op, which reads its 10 MB of pace rows
# before its items: 0.17 s that ran after the queue's read now runs under it, ar-10008). A fourth
# argument `items` says the caller reads only .items (epics): the drain, a flow over every
# sample, is null then. The live rows, their open phases (names) and the slots go through
# bench_read, so a concurrent section can read them first (epics_json).
forecast_json() {
  local t="$1" queue="${2:-}" items="${3:-}" f=null live names sc="$SCORES" map=/dev/null slots
  [ "${4:-}" = items ] || { f=$(bench_store flow --rows <(progress_cat) --from "$((t - BENCH_WINDOW_H * 3600))" --to "$t") || return 1; }
  live=$(bench_read live_now)
  [ -s "$sc" ] || sc=/dev/null
  [ -r "$BENCH_PROJECT_MAP" ] && map=$BENCH_PROJECT_MAP
  slots=$(queue_slots) || slots=''
  names=$(bench_read live_open_phases <<<"$live")
  local it=(--items /dev/stdin)
  [ "$items" = "!" ] && it=(--no-items)
  # the schedule, the band, the drain and the placed items: forecast.rs
  forecast_items "$items" | bench_store forecast --now "$t" --win "$BENCH_WINDOW_H" --names <(printf '%s\n' "$names") --queue <(printf '%s' "$queue") \
    "${it[@]}" --iphases <(forecast_iphases "$items") --slots "$slots" --flow <(printf '%s\n' "$f") \
    --default-min "$BENCH_DEFAULT_PHASE_MIN" --basis-min "$BENCH_BASIS_MIN_N" \
    "${CAL_FLAGS[@]}" --map "$map" \
    --live <(printf '%s\n' "$live") --pace <(bench_read progress_pace) --scores "$sc"
}

# forecast_items <items json lines|"-"|"!"> -> forecast_json's items: the lines given, with "-" the open items of the
# whole queue (none when it cannot be read), nothing for "!". The "-" read is held whole before it is printed:
# bench_read prints under its lock, and a reader that has not drained the pipe yet (the store op reads its
# --iphases first) would hold forecast_iphases' read of the same command on that lock for good
forecast_items() {
  local x
  case "$1" in
    -) x=$(bench_read $BENCH_ALL_ITEMS_CMD 2>/dev/null | jq -c 'select(.state != "done")') || :; printf '%s\n' "$x" ;;
    !) ;;
    *) printf '%s\n' "$1" ;;
  esac
}

# forecast_iphases <items json lines|"-"|"!"> -> {<slug>: its plan's open phases} for each item that names its plan and
# carries no `phases:` (one added with agent-queue add --plan counts those); {} with none
forecast_iphases() {
  local x
  x=$(forecast_items "$1" | jq -r 'select((.plan // "") != "" and (.phases // "") == "") | [.slug, .plan] | @tsv' 2>/dev/null \
    | while IFS=$'\t' read -r slug pf; do
        printf '{"%s":%s}\n' "$slug" "$(plan_session_phases "$pf" | jq 'map(select(.state == "open")) | length')"
      done | jq -cs 'add // {}')
  printf '%s\n' "${x:-"{}"}"
}

# cmd_forecast [--json] [--queue] [--baseline <label>]: when the live work should be done, and in
# what order. --baseline freezes it into forecasts.jsonl, queue included, for vs to compare.
cmd_forecast() {
  local json=0 withq=0 label='' t fc queue='' items
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --queue) withq=1; shift ;;
      --baseline) label="${2:-}"; [ -n "$label" ] || { say "--baseline needs a label"; return 2; }; withq=1; shift 2 ;;
      *) say "usage: fleet-bench forecast [--json] [--queue] [--baseline <label>]"; return 2 ;;
    esac
  done
  has_progress || { say "no samples yet: run fleet-bench sample"; return 1; }
  t=$(now)
  [ "$withq" = 0 ] || queue=$($BENCH_QUEUE_CMD 2>/dev/null) || { say "the dispatch queue could not be read; forecast without it"; queue=''; }
  items=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) || { say "the agent queue could not be read; forecast without its items"; items='!'; }
  fc=$(forecast_json "$t" "$queue" "$items") || return 1
  [ -z "$items" ] || [ "$items" = "!" ] || jq -e ".items.slots_known != false" <<<"$fc" >/dev/null || say "the dispatcher's slot count is unread, zero or stale (stats drops the last pass's headroom after 45 min); placing queue items on 1 slot"
  if [ -n "$label" ]; then
    mkdir -p "$DIR"
    jq -c --arg l "$label" '{label: $l} + .' <<<"$fc" >> "$FORECASTS"
    say "baseline $label frozen in $FORECASTS"
  fi
  if [ "$json" = 1 ]; then printf '%s\n' "$fc"; return 0; fi
  bench_store forecast-text <<<"$fc"
}

# baseline_pick [label|latest] -> the newest frozen forecast with that label, or the newest of all
baseline_pick() {
  local l="${1:-latest}"
  [ -s "$FORECASTS" ] || return 1
  jq -cs --arg l "$l" 'map(select($l == "latest" or .label == $l)) | last // empty' "$FORECASTS" | grep .
}

# cmd_vs [<label>|latest] [--json]: a frozen forecast against what the fleet did since
cmd_vs() {
  local json=0 label=latest b t
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      -*) say "usage: fleet-bench vs [<label>|latest] [--json]"; return 2 ;;
      *) label="$1"; shift ;;
    esac
  done
  b=$(baseline_pick "$label") || { say "no baseline $label: freeze one with fleet-bench forecast --baseline <label>"; return 1; }
  t=$(now)
  local opt=(--now "$t")
  [ "$json" = 1 ] || opt+=(--text)
  bench_store vs --rows <(progress_since "$(jq -r .made_epoch <<<"$b")") --baseline <(printf '%s\n' "$b") "${opt[@]}"
}

# new_forecast_scores <now> -> a score for each frozen forecast that resolved and has none yet.
# A forecast frozen with no scheduled session has no end to measure, so it is never scored.
new_forecast_scores() {
  local t="$1" b k min
  [ -s "$FORECASTS" ] || return 0
  local todo
  todo=$(jq -cs --slurpfile d <(cat "$FORECAST_SCORES" 2>/dev/null) '
    ($d | map("\(.label) \(.made_epoch)")) as $done | .[] | select((.schedule // [] | length) > 0) | select(("\(.label) \(.made_epoch)") as $k | $done | index($k) | not)' "$FORECASTS")
  [ -n "$todo" ] || return 0
  min=$(jq -s 'map(.made_epoch) | min' <<<"$todo")
  bench_store forecast-scores --rows <(progress_since "$min") --todo <(printf '%s\n' "$todo") --now "$t" --horizon "$BENCH_FORECAST_HORIZON_H"
}

# cmd_flow [--from T] [--to T] [--json] [--hourly]: phases in against phases out over a window
cmd_flow() {
  local from='' to='' json=0 hourly=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --from) from=$(throughput_epoch "${2:-}") || return 2; shift 2 ;;
      --to) to=$(throughput_epoch "${2:-}") || return 2; shift 2 ;;
      --json) json=1; shift ;;
      --hourly) hourly=1; shift ;;
      *) say "usage: fleet-bench flow [--from T] [--to T] [--json] [--hourly]"; return 2 ;;
    esac
  done
  [ -n "$to" ] || to=$(now)
  [ -n "$from" ] || from=$((to - BENCH_WINDOW_H * 3600))
  [ "$to" -gt "$from" ] || { say "--to must be after --from"; return 2; }
  has_progress || { [ "$json" = 1 ] && echo null || echo "flow: no samples yet"; return 0; }
  local opt=(--from "$from" --to "$to")
  [ "$hourly" = 1 ] && opt+=(--hourly)
  [ "$json" = 1 ] || opt+=(--text)
  bench_store flow --rows <(progress_cat) "${opt[@]}"
}

# epic_projects [project] -> one JSON line per project with its roadmap: {name, profile, dir, rm,
# ideas, briefs}, only the named one when given. A project whose roadmap cannot be read is left out
# and named on stderr. The roadmap (2 MB for agent-runtime) goes in as text between a head and a
# tail jq made, never parsed here: a parse to wrap it and another to slurp the lines were 0.18 s of
# a page's read (ar-10008). notes writes it as one compact line, so its newline is all tr drops.
epic_projects() {
  local stats name profile dir ideas head tail rmf f rpid= rc=0 rrc=0 files
  rmf=$(scratch_mktemp) || return 1
  # a named project's roadmap is read beside the stats, not after them (ar-8853)
  if [ -n "${1:-}" ]; then
    $BENCH_ROADMAP_CMD "$1" --json >"$rmf" 2>/dev/null &
    rpid=$!
  fi
  # the named project is asked for by name: notes reads only its sheets, not all twenty (ar-9942); the jq still
  # filters, so a notes that ignores the name gives the same row
  stats=$(bench_read $BENCH_PROJECTS_CMD ${1:+"$1"} 2>/dev/null | jq -ce --arg p "${1:-}" 'arrays | if $p == "" then . else map(select(.name == $p)) end') || rc=1
  [ -z "$rpid" ] || wait "$rpid" || rrc=1
  [ "$rc" -eq 0 ] || { rm -f -- "$rmf"; return 1; }
  while IFS=$'\t' read -r name profile dir; do
    ideas=$(grep -c '^- \[ \]' "$dir/ideas.md" 2>/dev/null) || ideas=0
    files=()
    for f in "$dir"/docs/briefs/*.md; do [ -f "$f" ] && files+=("$f"); done
    # one awk over every brief for their Epic: lines, not one awk and one jq per brief
    { IFS= read -r head; IFS= read -r tail; } < <(
      # bounded: $ideas is a count
      { [ ${#files[@]} -eq 0 ] || awk -v k=Epic -v multi=1 "$_EPIC_LINE_AWK" "${files[@]}"; } \
        | jq -rRn --arg n "$name" --arg p "$profile" --arg d "$dir" --argjson i "$ideas" \
            '([inputs | split("\t") | {key: .[0], value: .[1]}] | from_entries) as $e
             | "{\"name\":\($n | tojson),\"profile\":\($p | tojson),\"dir\":\($d | tojson),\"rm\":",
               ",\"ideas\":\($i),\"briefs\":\($ARGS.positional | map({file: ., epic: ($e[.] // "")}) | tojson)}"' \
            --args "${files[@]}")
    if [ -z "$rpid" ]; then rrc=0; $BENCH_ROADMAP_CMD "$name" --json >"$rmf" 2>/dev/null || rrc=1; fi
    # a roadmap is a JSON array, checked whole (50 ms on 2 MB): a cut-off one spliced in would fail every project's read
    if [ "$rrc" -eq 0 ] && [ -n "$tail" ] && jq -e 'type == "array"' <"$rmf" >/dev/null 2>&1; then
      printf '%s' "$head"; tr -d '\n' <"$rmf"; printf '%s\n' "$tail"
    else
      say "epics: no roadmap for $name"
    fi
  done < <(jq -r '.[] | [.name, .profile // "", .dir // ""] | @tsv' <<<"$stats")
}

# epic_scores -> every epic score, oldest first (each project's outcomes/<p>/epics/scores.jsonl)
epic_scores() {
  local f
  for f in "$BENCH_OUTCOMES_DIR"/*/epics/scores.jsonl; do [ -s "$f" ] && cat "$f"; done
}

# of_project <name> -> stdin's JSON lines, only those that name that project (all of them with no name). A text filter
# ahead of jq: the join keys everything by project, and 9.5k baseline rows of 25 projects were 0.15 s of a page's join
# for one project's 600 (ar-9980). A row that holds the text elsewhere (a title) passes and is keyed out by the join.
of_project() { if [ -n "${1:-}" ]; then grep -F -- "\"project\":\"$1\"" || :; else cat; fi; }

# epics_read_projects [project] -> epic_projects as one JSON array, nothing when the stats could not be read
# epic_projects' lines are compact JSON, so commas join them; a jq slurp re-parsed 2 MB (ar-10008)
epics_read_projects() {
  local out
  out=$(epic_projects "${1:-}" | awk 'BEGIN { printf "[" } { printf "%s%s", (NR > 1 ? "," : ""), $0 } END { print "]" }') \
    && printf '%s\n' "$out"
}

# epics_read_items -> every queue item, done included, as one JSON array; nothing when the queue could not be read
epics_read_items() { local out; out=$(bench_read $BENCH_ALL_ITEMS_CMD 2>/dev/null | jq -cs .) && printf '%s\n' "$out"; }

# epics_read_accuracy -> the ETA accuracy per basis over every epic score, for epics_json to read beside its other sections
epics_read_accuracy() { bench_store accuracy --scores <(epic_scores) "${CAL_FLAGS[@]}"; }

# epics_warm_forecast: epics_json's sections that warm the forecast's four cached reads, beside the items read it
# waits on; without flock bench_read caches nothing, so it would run them twice
epics_warm_forecast() {
  command -v flock >/dev/null || return 0
  par_go live bench_read live_now
  par_go names bench_read live_open_phases < <(bench_read live_now)
  par_go slots queue_slots
  par_go pace bench_read progress_pace
}

# epics_read_forecast <now> -> the forecast's .items over the open queue items (an unread queue counts as
# none); null with no samples or when the forecast fails
epics_read_forecast() {
  local fc=null
  if has_progress; then
    fc=$(forecast_json "$1" "" - items | jq -c '.items') || fc=null
  fi
  printf '%s\n' "${fc:-null}"
}

# epics_json's keyed lookups, made once and not scanned per epic or per item: a scan per epic of every row and
# plan, and of every plan per active item, was most of the 1.3 s join over 335 epics and 655 plans (ar-7871).
# by_epic: rows or plans in -> {<epic>: [them]}, in their order (a group_by: a reduce that appended to each list
# copied it, 0.2 s over 7k roadmap rows, ar-10008); plan_files: plans in -> the set of their file names;
# unlinked_plans($plans; $PB): active items in -> the plans they name that no read plan is;
# plan_keyed: items in -> the keys names_plan reads (plan_names), made once per item and not once per plan, for
# names_base to test: 0.35 s of a 0.58 s join (ar-8853). A plan file is a .md, so an item with no plan: field
# and no ".md" in its task names none and is left out
EPICS_JQ='
def plan_keyed: map(plan_names | select(.b != null or (.t | contains(".md"))));
# plan_counts: plan_keyed items in -> {<name>: how many of them name it}, each item counted once under its plan: name
# and each "/<name>.md" in its task, to the first ".md" after the slash; names_base run over every item for each of
# 500 plans was 80 ms of the join (ar-10008). The two agree for a name that ends in its one ".md" (one_md), which
# every plan file has; any other name is counted by names_base.
def plan_counts: map([.b // empty, (.t | match("/([^/]*?\\.md)"; "g") | .captures[0].string)] | unique[])
  | group_by(.) | map({key: .[0], value: length}) | from_entries;
def one_md: type == "string" and endswith(".md") and (.[:-3] | contains(".md") | not);
def by_epic: map(select(.epic != null)) | group_by(.epic) | map({key: .[0].epic, value: .}) | from_entries;
def plan_files: map({key: (.file | split("/") | last), value: true}) | from_entries;
def unlinked_plans($plans; $PB): map(select((.plan // "") != "") | . as $i
  | select(($PB[.plan | split("/") | last] | not) and all($plans[]; . as $pl | $i | names_plan($pl.file) | not)) | .plan) | unique;
'

# epics_json <now> [project] -> one object: per project (only the named one when given) its flow counts, unlinked lists, ETA accuracy and
# epics; per epic its brief, plans and phases, leaf rows, items, PRs, the derived step, an ETA
# for open work, the newest frozen baseline, on track or behind, and its score once landed.
# An open leaf whose item is on the forecast takes that item's end; the rest (the open leaves
# with no scheduled item, or the plan phases no active item carries, whichever is more) run one
# after another, after the agent queue drains, at the repo's calibrated phase pace.
# The reads are side by side (par_go), one bench_read each, so the forecast's live rows and slots
# start with the roadmaps and the plans, not after them: one project's epics took 16s in a row,
# every Prefix+p preview move (ar-1140). The sections go to jq as the files they are: a bash read of the 3 MB
# of them was 0.14 s (ar-10008).
epics_json() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads epics_json "$@"; return; }
  local t="$1" PAR PAR_PIDS head= map=/dev/null
  par_open || return 1
  par_go pj epics_read_projects "${2:-}"
  par_go plans epic_plans
  par_go items epics_read_items
  epics_warm_forecast
  par_go fc epics_read_forecast "$t"
  par_go ac epics_read_accuracy
  par_wait
  [ -s "$PAR/pj" ] || return 1
  IFS= read -r -n 2 head <"$PAR/pj"
  if [ "$head" = "[]" ]; then
    if [ -n "${2:-}" ]; then say "epics: no project $2: not listed, or its roadmap could not be read"
    else say "epics: no project could be read"; fi
    return 1
  fi
  [ -s "$PAR/items" ] || { say "epics: the agent queue could not be read"; echo '[]' >"$PAR/items"; }
  [ -s "$PAR/fc" ] || echo null >"$PAR/fc"
  [ "$(<"$PAR/ac.rc")" = 0 ] || return 1
  [ -r "$BENCH_PROJECT_MAP" ] && map=$BENCH_PROJECT_MAP
  # bounded: a number, flag or timestamp
  jq -cn --argjson t "$t" --slurpfile pj "$PAR/pj" --slurpfile items "$PAR/items" \
     --slurpfile fc "$PAR/fc" --slurpfile map "$map" --slurpfile base <(of_project "${2:-}" 2>/dev/null <"$EPIC_BASELINES") \
     --slurpfile plans "$PAR/plans" --slurpfile sc <(epic_scores | of_project "${2:-}") --slurpfile ac "$PAR/ac" \
     "$JQ_LIB$PLAN_ITEMS_JQ$EPICS_JQ"'
    ($map[0] // {}) as $map | $pj[0] as $pj | $items[0] as $items | $plans as $plans | $fc[0] as $fc
    | ($base | group_by([.project, .epic]) | map({key: "\(.[0].project)/\(.[0].epic)",
        value: (sort_by(.made_epoch) | last + {n: length})}) | from_entries) as $B
    | ($sc | map({key: "\(.project)/\(.epic)", value: .}) | from_entries) as $S
    | ($ac | INDEX(.basis)) as $acc
    | ($items | map(select((.row // "") | test(":"))) | group_by(.row) | map({key: .[0].row, value: .}) | from_entries) as $byrow
    | ($items | map(select(.state != "done"))) as $act | ($act | plan_keyed) as $actn | ($actn | plan_counts) as $PC
    | ($plans | by_epic) as $PE | ($plans | plan_files) as $PB
    | {made_epoch: $t, made_at: ($t | iso),
       projects: [$pj[] | . as $P
      | ([$P.rm[].epics[]] | unique_by(.id) | map(. + {state: "open"})) as $open
      | ([$P.rm[].closed_epics[]] | unique_by(.id) | map(. + {state: "closed"})) as $closed
      | ([$P.rm[].rows[]] | unique_by(.id)) as $rows
      | (($open + $closed) | map({key: .id, value: true}) | from_entries) as $E
      | ($rows | INDEX(.id)) as $R
      # a leaf climbs its #of/ links to the epic above it, three levels at most (story, subtask)
      | def up($id; $n): ($R[$id].parent // "") as $p
          | if $p == "" then null elif $E[$p] then $p elif $n > 0 then up($p; $n - 1) else null end;
      ($rows | map(. + {epic: up(.id; 2)})) as $lv | ($lv | by_epic) as $LV
      | (($map.trackers // {})[$P.name].repo // $P.name) as $repo
      | (if $fc == null then null else ($fc.pace.repos[$repo] // $fc.pace.fleet) end) as $pace
      | [($open + $closed)[] | . as $e | "\($P.name)/\($e.id)" as $k
        | ($LV[$e.id] // []) as $er
        | ($er | map(. as $r | $byrow["\($P.name):\($r.id)"] // [] | .[]
                     | {slug, state, pr: (.pr // null), row: $r.id})) as $ei
        | ($PE[$e.id] // [] | map(. as $pl
            | ($pl.file | split("/") | last) as $b
            | (if $b | one_md then $PC[$b] // 0 else $actn | map(select(names_base($b))) | length end) as $na
            | {file, done: (.phases | map(select(.state != "open")) | length), total: (.phases | length),
               open: (.phases | map(select(.state == "open") | .name)), queued: $na})) as $ep
        | ($P.briefs | map(select(.epic == $e.id)) | first | .file // null) as $brief
        | ($e.state == "closed" or ($e | leaves_landed)) as $over
        | (if $e.state == "closed" and $e.verified then "verified" elif $over then "landed"
           elif ($er | length) > 0 then "rows" elif ($ep | length) > 0 then "plan" elif $brief != null then "brief" else "epic" end) as $step
        | (if $over then {eta: null, why: null}
           else ($er | map(select(.state != "done")) | map(. as $r
                   | ($byrow["\($P.name):\($r.id)"] // [] | map(select(.state != "done") | ($fc.ends // {})[.slug] // empty) | first))) as $ends
             | ($ends | map(select(. != null))) as $sch
             # the phases of a backfilled plan are the stories of its epic, so the two are the same work:
             # the larger count is the tail, never their sum
             | ([($ends | map(select(. == null)) | length), ($ep | map([(.open | length) - .queued, 0] | max) | add // 0)] | max) as $tail
             | if ($sch | length) == 0 and $tail == 0 then {eta: null, why: "no rows or plan phases filed"}
               elif $tail > 0 and $pace == null then {eta: null, why: "no phase pace measured yet"}
               else (if $tail == 0 then "queue" elif ($sch | length) == 0 then "pace(\($pace.basis))" else "queue+pace(\($pace.basis))" end) as $basis
                 | ([$sch[].p50] + (if $tail > 0 then [([$t, $fc.finish_p50 // $t] | max) + $tail * $pace.P] else [] end) | max | floor) as $p50
                 | ([$sch[].slow] + (if $tail > 0 then [([$t, $fc.finish_slow // $t] | max) + $tail * $pace.S] else [] end) | max | floor) as $slow
                 | ($acc[$basis | kind].factor) as $f
                 | {eta: {p50: $p50, slow: ([$slow, $p50] | max), basis: $basis, scheduled: ($sch | length), unscheduled: $tail,
                          factor: $f, cal_p50: (if $f == null then null else ($t + ($p50 - $t) * $f | floor) end)}, why: null}
               end end) as $x
        | $B[$k] as $b
        | {id: $e.id, title: $e.title, system: ($e.system // ""), version: $e.version, state: $e.state, verified: $e.verified, proof: $e.proof,
           open: $e.open, done: $e.done, open_weight: $e.open_weight, done_weight: $e.done_weight,
           progress: ratio($e.done_weight; $e.open_weight + $e.done_weight), step: $step, brief: $brief, plans: $ep,
           rows: ($er | map({id, kind, title, size, state, prs})), items: $ei,
           prs: ([$er[].prs[]?, ($ei[].pr | select(. != null) | tostring | split(" ")[])] | unique),
           eta: $x.eta, no_eta: $x.why,
           baseline: (if $b == null then null else $b | {made_epoch, reason, total, total_weight, p50, slow, basis, n} end),
           track: (if $b == null or $x.eta == null then null
                   elif $t > $b.p50 or $x.eta.p50 > $b.slow then "behind" else "on track" end),
           score: $S[$k]}] as $eps
      | ($sc | map(select(.project == $P.name and .ratio != null))) as $ps
      | {project: $P.name, profile: $P.profile, repo: $repo, pace: $pace,
         flow: {ideas: ($P.ideas + ($rows | map(select(.kind == "decide" and .state != "done")) | length)),
                briefs: ($P.briefs | length), plans: ($eps | map(.plans | length) | add // 0), epics: ($eps | length),
                rows: ($lv | map(select(.epic != null)) | length),
                landed: ($eps | map(select(.step == "landed")) | length), verified: ($eps | map(select(.step == "verified")) | length)},
         unlinked: {rows: ($lv | map(select(.epic == null and .state != "done") | .id)),
                    plans: ($act | map(select(.project == $P.name)) | unlinked_plans($plans; $PB))},
         accuracy: {scored: ($ps | length), median_ratio: ($ps | map(.ratio) | median),
                    on_time: ($ps | map(select(.verdict == "ahead")) | length), within_slow: ($ps | map(select(.within_slow)) | length)},
         epics: $eps}]}'
}

# epic_freeze <epics json> <now> -> a baseline line for each open epic with an ETA that has none
# yet (first seen: an epic is filed only on a human yes) or whose total moved since its newest
# (scope: a story added or dropped, or resized)
epic_freeze() {
  # bounded: a number, flag or timestamp
  jq -c --argjson t "$2" '.projects[] | .project as $p | .epics[]
    | select(.eta != null and (.baseline == null or .baseline.total != (.open + .done)
                               or .baseline.total_weight != (.open_weight + .done_weight)))
    | {project: $p, epic: .id, title, made_epoch: $t, reason: (if .baseline == null then "first seen" else "scope" end),
       total: (.open + .done), total_weight: (.open_weight + .done_weight), done_weight,
       p50: .eta.p50, slow: .eta.slow, cal_p50: .eta.cal_p50, basis: .eta.basis}' <<<"$1"
}

# epic_score <epics json> <now> -> a score for each epic whose newest baseline has none and
# whose leaves have all landed (or that closed): actual against frozen, raw, as vs scores a
# forecast. Landing is seen by the sample, so it is as exact as the sample cadence.
epic_score() {
  # bounded: a number, flag or timestamp
  jq -c --argjson t "$2" "$JQ_LIB"'.projects[] | .project as $p | .epics[]
    | select(.baseline != null and (.step == "landed" or .step == "verified")
             and (.score == null or .score.made_epoch != .baseline.made_epoch))
    | .baseline as $b
    | {project: $p, epic: .id, title, made_epoch: $b.made_epoch, reason: $b.reason, baselines: $b.n, basis: $b.basis,
       landed_epoch: $t, pred_p50: $b.p50, pred_slow: $b.slow,
       ratio: (if $b.p50 > $b.made_epoch then (($t - $b.made_epoch) / ($b.p50 - $b.made_epoch) | round2) else null end),
       error_min: (($t - $b.p50) / 60 | floor), within_slow: ($t <= $b.slow),
       verdict: (if $t <= $b.p50 then "ahead" else "behind" end), prs: .prs}' <<<"$1"
}

# epics_sample <now>: freeze the baselines and write the scores this sample owes, and say how
# many. Each score goes to its project's outcomes/<p>/epics/scores.jsonl.
epics_sample() {
  local t="$1" ej fr sc p
  ej=$(epics_json "$t") || return 1
  fr=$(epic_freeze "$ej" "$t") || return 1
  sc=$(epic_score "$ej" "$t") || return 1
  [ -n "$fr" ] && printf '%s\n' "$fr" >> "$EPIC_BASELINES"
  if [ -n "$sc" ]; then
    for p in $(jq -r .project <<<"$sc" | sort -u); do
      mkdir -p "$BENCH_OUTCOMES_DIR/$p/epics"
      jq -c --arg p "$p" 'select(.project == $p)' <<<"$sc" >> "$BENCH_OUTCOMES_DIR/$p/epics/scores.jsonl"
    done
  fi
  say "epics: $(grep -c . <<<"$fr") baselines frozen, $(grep -c . <<<"$sc") scored"
}

# cmd_epics [--json] [--project P]: each feature's chain and ETA, per project
cmd_epics() {
  local json=0 proj='' ej
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --project) proj="${2:-}"; [ -n "$proj" ] || { say "--project needs a name"; return 2; }; shift 2 ;;
      *) say "usage: fleet-bench epics [--json] [--project P]"; return 2 ;;
    esac
  done
  # --json streams the 1.4 MB, not held in a variable first (ar-10008)
  if [ "$json" = 1 ]; then epics_json "$(now)" "$proj"; return; fi
  ej=$(epics_json "$(now)" "$proj") || return 1
  jq -r "$JQ_LIB"'
    def cut($n): if length > $n then .[:$n - 3] + "..." else . end;
    def when: if .eta == null then "no ETA: \(.no_eta // "-")"
      else "ETA \(.eta.cal_p50 // .eta.p50 | hm) (slow \(.eta.slow | hm)) \(.eta.basis)\(if .eta.factor != null then " x\(.eta.factor)" else "" end)" end;
    .made_epoch as $t
    | (.projects | map(.epics[]) ) as $all
    | "epics \($t | hm): \($all | map(select(.state == "open" and .step != "landed")) | length) open, \($all | map(select(.step == "landed")) | length) landed, \($all | map(select(.step == "verified")) | length) verified, \($all | map(select(.score != null)) | length) scored",
      (.projects[] | select((.epics | length) > 0 or (.unlinked.plans | length) > 0)
       | "",
         "\(.project)  ideas \(.flow.ideas) | briefs \(.flow.briefs) | plans \(.flow.plans) | epics \(.flow.epics) | rows \(.flow.rows) | landed \(.flow.landed) | verified \(.flow.verified)"
           + (if .accuracy.scored > 0 then "  ETAs scored \(.accuracy.scored), median ratio \(.accuracy.median_ratio), \(.accuracy.on_time) on time" else "" end),
         (.epics | sort_by(.state != "open", .step == "landed", -(.eta.p50 // 0)) | .[]
          | "  \(.id)  \(.title | cut(48))  [\(.step)]  \(.done)/\(.open + .done)"
            + (if .state == "open" and .step != "landed" then "  \(when)\(if .track != null then ", \(.track)" else "" end)"
               elif .score != null then "  landed \(.score.landed_epoch | hm), ratio \(.score.ratio // "-"), \(.score.verdict)" else "" end)),
         (if (.unlinked.rows | length) > 0 then "  \(.unlinked.rows | length) open rows with no epic" else empty end),
         (if (.unlinked.plans | length) > 0 then "  plans with no epic: " + (.unlinked.plans | map(split("/") | last) | join(", ")) else empty end))' <<<"$ej"
}
