# shellcheck shell=bash
# fleet-bench lib/forecast.sh: Throughput and completion forecasts: the throughput, forecast, vs, flow and epics subcommands, plus the epic scores the sampler records.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# The before and after any slot, hold or pace change has to state: load and idle are proxies, and the
# outcome is merges per hour and queue wait (dotfiles lessons, 2026-10-30).
cmd_throughput() {
  local from='' to='' snap='null' merges queue='' at=now
  while [ $# -gt 0 ]; do
    case "$1" in
      --from) from=$(throughput_epoch "${2:-}") || return 2; shift 2 ;;
      --to) to=$(throughput_epoch "${2:-}") || return 2; at=''; shift 2 ;;
      *) say "usage: fleet-bench throughput [--from T] [--to T]"; return 2 ;;
    esac
  done
  [ -n "$to" ] || to=$(now)
  [ -n "$from" ] || from=$((to - 7200))
  [ "$to" -gt "$from" ] || { say "--to must be after --from"; return 2; }
  snap=$(prom_snapshot "$to") || snap='null'
  merges=$(merge_rows "$to" "$from")
  # The exporter's own quantiles over the jobs finished in 24h, GitHub's runners' as pool github-hosted (POOL_HOSTED); a fixture has none.
  [ -n "${BENCH_PROM_TSV:-}" ] || queue=$(prom_q "label_replace(github_job_queue_seconds, $POOL_HOSTED)" "$to")
  # Merges and the snapshot grow with the window and the fleet, so they go by file, never an argument (128 KB each).
  # A host with no run ledger (no playground runs there) has its runs unread, never zero failed runs.
  local ledger=missing
  [ -f "$BENCH_RUNS_TSV" ] && [ -r "$BENCH_RUNS_TSV" ] && ledger=read
  bench_store throughput-text --from "$from" --to "$to" --at "$at" --snap <(printf '%s\n' "$snap") \
    --merges <(printf '%s\n' "$merges") --queue <(printf '%s\n' "$queue") --runs <(runs_between "$from" "$to") --ledger "$ledger"
}

# throughput --check [--to T] -> one line on the queue items that closed ok (not jobs) in the 24h to T (now), rc 1
# under finished_items_day_min in KPI_THRESHOLDS, rc 2 when the done items or that bound are unreadable: the probe of
# the Sentinel watch fleet-throughput. The count and the bar are the binary's (`fleet-bench store finished`,
# .local/src/fleet/src/bench/finished.rs). Start failures page through queue-starved (fleet-dispatch starts_failing);
# this reads what finishes. Why: finished items fell 604 -> 290 -> 84 a day over 2026-12-12..14 and nothing paged for 42h (ar-10067).
# The day directories go by finish day, so two days back covers the 24h in any zone.
throughput_check() {
  local to items
  case "$#:${1:-}" in 0:) to=$(now) ;; 2:--to) to=$(throughput_epoch "$2") || return 2 ;; *) say "usage: fleet-bench throughput --check [--to T]"; return 2 ;; esac
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --keys finished,mode,status --since "$(date -d "@$((to - 2 * 86400))" +%F)" 2>/dev/null) || { echo "unreadable: the agent queue's done items (agent-queue list --state done)"; return 2; }
  bench_store finished --now "$to" --limits <(kpi_limits) --items <(printf '%s\n' "$items")
}

# How long a burst's jobs waited for a runner, per run and runner kind: the measure a shard, picker or
# capacity change is judged by (ci.md "Queue waits"). A job's wait is created_at to started_at, counted
# for a job a runner took (runner_name set); one no runner has taken yet waits until --to and counts as
# `still queued`, and one cancelled before any runner took it is `unrun`. The jobs come from the job archive
# and the branch from the run ledger, each through its one reader; a Forgejo run is skipped, as its jobs
# never name a runner. Why: three checks (ar-8305, ar-8455, ar-8890) rebuilt this by hand over jobs.jsonl.
cmd_waits() {
  local repo="$BENCH_WAITS_REPO" job="$BENCH_WAITS_JOB" from='' to='' json='' since jobs runs
  local usage='usage: fleet-bench waits [--repo R] [--job PREFIX] [--from T] [--to T] [--json]'
  while [ $# -gt 0 ]; do
    case "$1" in
      --repo|--job|--from|--to) [ -n "${2:-}" ] || { say "$usage"; return 2; } ;;&
      --repo) repo=$2; shift 2 ;;
      --job) job=$2; shift 2 ;;
      --from) from=$(throughput_epoch "$2") || return 2; shift 2 ;;
      --to) to=$(throughput_epoch "$2") || return 2; shift 2 ;;
      --json) json=--json; shift ;;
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
  bench_store waits --to "$to" --job "$job" --repo "$repo" ${json:+--json} \
    --jobs <(printf '%s\n' "$jobs") --runs <(printf '%s\n' "$runs")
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
  b=$(bench_store baseline-pick --rows "$FORECASTS" --label "$label") || { say "no baseline $label: freeze one with fleet-bench forecast --baseline <label>"; return 1; }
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

# epics_read_projects [project] -> epic_projects as one JSON array, nothing when the stats could not be read
# epic_projects' lines are compact JSON, so commas join them; a jq slurp re-parsed 2 MB (ar-10008)
epics_read_projects() {
  local out
  out=$(epic_projects "${1:-}" | awk 'BEGIN { printf "[" } { printf "%s%s", (NR > 1 ? "," : ""), $0 } END { print "]" }') \
    && printf '%s\n' "$out"
}

# epics_read_items -> every queue item, done included, as one JSON array; nothing when the queue could not be read
epics_read_items() { local out; out=$(bench_read $BENCH_ALL_ITEMS_CMD 2>/dev/null | jq -cs .) && printf '%s\n' "$out"; }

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

# epics_json <now> [project] -> one object: per project (only the named one when given) its flow counts, unlinked lists, ETA accuracy and
# epics; per epic its brief, plans and phases, leaf rows, items, PRs, the derived step, an ETA
# for open work, the newest frozen baseline, on track or behind, and its score once landed.
# An open leaf whose item is on the forecast takes that item's end; the rest (the open leaves
# with no scheduled item, or the plan phases no active item carries, whichever is more) run one
# after another, after the agent queue drains, at the repo's calibrated phase pace.
# The reads are side by side (par_go), one bench_read each, so the forecast's live rows and slots
# start with the roadmaps and the plans, not after them: one project's epics took 16s in a row,
# every Prefix+p preview move (ar-1140). The sections go to `store epics-json` (bench/epics.rs) as the files they are:
# a bash read of the 3 MB of them was 0.14 s (ar-10008).
epics_json() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads epics_json "$@"; return; }
  local t="$1" PAR PAR_PIDS head= map=/dev/null
  par_open || return 1
  par_go pj epics_read_projects "${2:-}"
  par_go items epics_read_items
  epics_warm_forecast
  par_go fc epics_read_forecast "$t"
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
  [ -r "$BENCH_PROJECT_MAP" ] && map=$BENCH_PROJECT_MAP
  # the plans (queue/epicplans.rs), the join, the baselines, the scores and their accuracy: bench/epics.rs
  bench_store epics-json --now "$t" ${2:+--project "$2"} --projects "$PAR/pj" --plan-dirs "$PLAN_DIRS" --items "$PAR/items" \
    --fc "$PAR/fc" --map "$map" --baselines "$EPIC_BASELINES" --outcomes "$BENCH_OUTCOMES_DIR" "${CAL_FLAGS[@]}"
}

# epics_sample <now>: freeze the baselines and write the scores this sample owes, and say how
# many. Each score goes to its project's outcomes/<p>/epics/scores.jsonl.
epics_sample() {
  local t="$1" ej fr sc
  ej=$(epics_json "$t") || return 1
  fr=$(bench_store epic-freeze --now "$t" <<<"$ej") || return 1
  sc=$(bench_store epic-score --now "$t" <<<"$ej") || return 1
  [ -n "$fr" ] && printf '%s\n' "$fr" >> "$EPIC_BASELINES"
  [ -n "$sc" ] && bench_store epics-split --dir "$BENCH_OUTCOMES_DIR" <<<"$sc"
  say "epics: $(grep -c . <<<"$fr") baselines frozen, $(grep -c . <<<"$sc") scored"
}

# cmd_epics [--json] [--project P]: each feature's chain and ETA, per project
cmd_epics() {
  local view=(--text) proj=''
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) view=(); shift ;;
      --project) proj="${2:-}"; [ -n "$proj" ] || { say "--project needs a name"; return 2; }; shift 2 ;;
      *) say "usage: fleet-bench epics [--json] [--project P]"; return 2 ;;
    esac
  done
  # --json streams the 1.4 MB, not held in a variable first (ar-10008); the text view is store epic-idle --text
  epics_idle_json "$(now)" "$proj" "${view[@]}"
}
