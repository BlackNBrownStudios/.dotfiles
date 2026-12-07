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
  # The exporter's own quantiles over the jobs finished in 24h; a recorded fixture has none.
  [ -n "${BENCH_PROM_TSV:-}" ] || queue=$(prom_q github_job_queue_seconds "$to" | jq -r '.data.result[] | [.metric.pool, .metric.quantile, .value[1]] | @tsv')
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

# queue_slots -> how many sessions fleet-dispatch keeps live: BENCH_QUEUE_SLOTS, else the pace target its
# last pass published (stats room_max_live, the `target` of `headroom --json`: what the Claude accounts
# carry, at most DISPATCH_TARGET_PRESENT or _AWAY). Unreadable or stale (stats drops it after 45 min)
# fails. One source, read, never restated.
queue_slots() {
  local n="${BENCH_QUEUE_SLOTS:-}"
  [ -n "$n" ] || n=$(bench_read $BENCH_DISPATCH_STATS_CMD 2>/dev/null | jq -r '.room_max_live // empty' 2>/dev/null)
  [[ "$n" =~ ^[0-9]+$ ]] && [ "$n" -gt 0 ] && printf '%s' "$n"
}

# progress_pace -> the progress rows that moved a session's (phases_done, phases_total), in file order:
# the first row of each session and plan, then each row whose pair differs from the one before it. The
# pace medians (phase_minutes) and the phases a plan has (ppp) read only those moves, so they read the
# 13k rows that carry them, not all 170k (grouping those was 4s of the forecast, ar-1737). awk reads
# the sampler's own compact jq -c rows by index(), no regex (0.3s; four match() calls were 2.5s), and
# the plan key is the rest of the row from "plan_file" on, so a row it cannot split is kept whole and
# a changed trailing field only keeps an extra row: a format change costs time, never a count. It reads
# file order, which the sampler's appends keep equal to epoch order per session.
progress_pace() {
  has_progress || return 0
  LC_ALL=C awk '
    function after(m,   i) { i = index($0, m); return i ? substr($0, i + length(m)) : "" }
    function head(x,   i) { i = index(x, ","); return i ? substr(x, 1, i - 1) : "" }
    { s = head(after("\"session_id\":")); d = head(after("\"phases_done\":")); t = head(after("\"phases_total\":")); p = after("\"plan_file\":")
      if (s == "" || d == "" || t == "" || p == "") { print; next }
      k = s SUBSEP p; v = d SUBSEP t
      if (!(k in last) || last[k] != v) { last[k] = v; print } }' <(progress_cat)
}

# forecast_json <now> [queue json lines] [items json lines|"!"] [items] -> one object: the schedule of
# every open phase, the fleet's all-done-by at both ends of the band, the drain against the
# last window's flow, the board rows behind the live work, and the agent queue's items placed
# on the dispatcher's slots ("!" when the queue could not be read, null in .items). A fourth
# argument `items` says the caller reads only .items (epics): the drain, a flow over every
# sample and a third of the time, is null then. The live rows and the slots go through
# bench_read, so a concurrent section can read them first (epics_json).
forecast_json() {
  local t="$1" queue="${2:-}" items="${3:-}" drain=true live names iphases sc="$SCORES" map=/dev/null slots
  [ "${4:-}" = items ] && drain=false
  live=$(bench_read live_now)
  [ -s "$sc" ] || sc=/dev/null
  [ -r "$BENCH_PROJECT_MAP" ] && map=$BENCH_PROJECT_MAP
  slots=$(queue_slots) || slots=''
  names=$(jq -r '[.session_id, .plan_file // ""] | @tsv' <<<"$live" | while IFS=$'\t' read -r sid pf; do
      [ -n "$pf" ] && printf '{"%s":%s}\n' "$sid" "$(plan_session_phases "$pf" | jq -c 'map(select(.state == "open") | .name)')"
    done | jq -cs 'add // {}')
  # an item with `phases:` (agent-queue add --plan) counts those; one that only names its plan, its plan's open phases
  iphases=$( [ "$items" = "!" ] || jq -r 'select((.plan // "") != "" and (.phases // "") == "") | [.slug, .plan] | @tsv' <<<"$items" 2>/dev/null \
    | while IFS=$'\t' read -r slug pf; do
        printf '{"%s":%s}\n' "$slug" "$(plan_session_phases "$pf" | jq 'map(select(.state == "open")) | length')"
      done | jq -cs 'add // {}')
  # bounded: a number, flag or timestamp; a numeric setting
  jq -cn --argjson t "$t" --argjson win "$BENCH_WINDOW_H" --slurpfile nm <(printf '%s\n' "$names") --rawfile queue <(printf '%s' "$queue") \
     --rawfile items <(printf '%s' "$items") --slurpfile ip <(printf '%s\n' "${iphases:-"{}"}") --arg slots "$slots" --argjson drain "$drain" \
     --argjson def "$BENCH_DEFAULT_PHASE_MIN" --argjson minb "$BENCH_BASIS_MIN_N" "${CAL_ARGS[@]}" --slurpfile map "$map" \
     --slurpfile live <(printf '%s\n' "$live") --slurpfile p <([ "$drain" = false ] || progress_cat) --slurpfile pace <(bench_read progress_pace) \
     --slurpfile s "$sc" "$JQ_LIB"'
    $nm[0] as $names
    | ($s | map(select(.done_epoch >= $t - $win * 3600) | .ratio // empty) | median) as $r24
    | (if $drain then $p | flow($t - $win * 3600; $t) else null end) as $f
    | ($live | schedule($t; $r24 // 1; $names)) as $sch
    | ($sch | map(.left) | add // 0) as $open
    | (if $f == null then null else $f.out_per_h - $f.net_in_per_h end) as $net
    | ($queue | split("\n") | map(select(. != "") | fromjson)) as $q
    | ($pace | map(select(.phases_total != null)) | group_by([.session_id, .plan_file]) | map(map(.phases_total) | max) | median) as $ppp
    | {made_epoch: $t, made_at: ($t | iso), slow_ratio: $r24,
       sessions: ($sch | length),
       unscheduled: ($live | map(select((.finished | not) and (.phases_total == null or .eta == null))) | length),
       open: $open}
      + ($sch | fleet_finish)
      + {drain: (if $f == null then null else {out_per_h: $f.out_per_h, in_per_h: $f.net_in_per_h,
                 epoch: (if $net > 0 then ($t + $open / $net * 3600 | floor) else null end)} end),
         queue: (if $queue == "" then null else {rows: ($q | length), ready: ($q | map(select(.state == "ready")) | length),
                 phases_per_plan: $ppp, phases: (($q | length) * ($ppp // 0) | floor)} end),
         schedule: $sch}
      + {items: (if $items == "!" then null else
          ($items | split("\n") | map(select(. != "") | fromjson)) as $it
          | ($it | map(.slug) | INDEX(.)) as $active
          | ($pace | group_by(.project) | map({key: .[0].project,
                value: (group_by([.session_id, .plan_file]) | map(phase_minutes) | add // [])}) | from_entries) as $byp
          | ($byp | [.[]] | add // []) as $every
          | ($s | accuracy($minn; $lo; $hi) | INDEX(.basis)) as $acc
          | ($sch | map({key: (.target | sub(":[0-9]+$"; "")), value: {P: .finish_p50, S: .finish_slow}}) | from_entries) as $onsch
          | ($slots | if . == "" then 1 else tonumber end) as $K
          # seconds a phase takes on each repo with enough measured phases, else the fleet: P as
          # calibrated, S at the slow ratio
          | def pace_of($pp): ($acc[$pp.basis | kind].factor // 1) as $fac
              | {P: ($pp.m * 60 * $fac), S: ($pp.m * 60 * ($r24 // 1)),
                 basis: ($pp.basis + (if $fac != 1 then " x\($fac)" else "" end))};
          ($byp | map_values(select(length >= $minb) | pace_of(pace_pick($minb; $def; [["project-median", .]])))) as $prp
          | pace_of(pace_pick($minb; $def; [["fleet-median", $every]])) as $flp
          | ($it | map(
              (($map[0].trackers // {})[.project].repo // .project) as $repo
              | ($prp[$repo] // $flp) as $pp
              | (.hold // "") as $h | ($h | sub("^after "; "") | sub(" closed .*$"; "") | split(" ")) as $pars
              | {slug, project, state, mode,
                 phases: ((.phases // "" | [splits(" +")] | map(select(. != "")) | length | select(. > 0)) // $ip[0][.slug] // (if .mode == "plan" then ($ppp // 1) else 1 end)),
                 P: $pp.P, S: $pp.S, basis: $pp.basis,
                 start: ((.started // .queued) | fromdateiso8601? // $t),
                 live: (if .state == "running" then $onsch[(.session // "") | if test(":") then sub(":"; "/") else "lab/" + . end] else null end),
                 after: (if ($h | startswith("after ")) and all($pars[]; $active[.] != null) then $pars else null end),
                 why: (if .state == "waiting" then "waiting on you"
                       elif .state == "review" then "on a PR"
                       elif ($h | startswith("after ")) and any($pars[]; $active[.] == null) then "after \($pars | join(" ")), which did not finish ok"
                       elif $h != "" and ($h | startswith("after ") | not) then "held: \($h)"
                       else null end)})) as $e
          | ($e | qplace($t; $K; "P")) as $a | ($e | qplace($t; $K; "S")) as $b
          | ($e | map(select(.live == null and $a.placed[.slug] != null)
                      | {slug, project, state, phases, basis, start: $a.placed[.slug].start,
                         p50: $a.placed[.slug].end, slow: $b.placed[.slug].end})) as $rows
          | {count: ($it | length), running: ($it | map(select(.state == "running")) | length),
             queued: ($it | map(select(.state == "queued")) | length),
             review: ($it | map(select(.state == "review")) | length),
             waiting: ($it | map(select(.state == "waiting")) | length),
             slots: $K, slots_known: ($slots != ""), on_schedule: ($e | map(select(.live != null)) | length),
             phases: ($rows | map(.phases) | add // 0),
             finish_p50: ($rows | map(.p50) | max), finish_slow: ($rows | map(.slow) | max),
             not_scheduled: ($e | map(select(.why != null) | {slug, why})
                             + ($a.behind | map({slug: ., why: "behind an item that is not scheduled"}))),
             schedule: ($rows | sort_by(.p50)),
             # when each scheduled item ends, live or placed, and the pace per repo (fleet-bench epics)
             ends: ($e | map(if .live != null then {key: .slug, value: {p50: .live.P, slow: .live.S}}
                             elif $a.placed[.slug] != null then {key: .slug, value: {p50: $a.placed[.slug].end, slow: $b.placed[.slug].end}}
                             else empty end) | from_entries),
             pace: {repos: $prp, fleet: $flp}} end)}'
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
  jq -r "$JQ_LIB"'
    "forecast \(.made_epoch | hm): \(.sessions) sessions with a plan, \(.open) phases open"
      + (if .unscheduled > 0 then " (\(.unscheduled) more with no plan or no estimate)" else "" end),
    "  all done by: median \(.median_p50 | hm), p90 \(.p90_p50 | hm), last \(.last_p50 | hm) (each estimate as calibrated)",
    "        slow: median \(.median_slow | hm), p90 \(.p90_slow | hm), last \(.last_slow | hm) (at the last 24h scored ratio, \(.slow_ratio // "none, so 1")x)",
    "  drain: " + (if .drain.epoch != null
      then "\(.drain.epoch | hm) at \(.drain.out_per_h)/h out against \(.drain.in_per_h)/h in (last 24h)"
      else "not draining at current inflow (in \(.drain.in_per_h)/h, out \(.drain.out_per_h)/h): no time until one of them changes" end),
    (if .items == null then "  agent queue: unreadable"
     elif .items.count == 0 then "  agent queue: empty"
     else .items as $i
       | "  agent queue: \($i.count) items (\($i.running) running, \($i.queued) queued, \($i.review) on a PR, \($i.waiting) waiting on you), \($i.phases) phases on \($i.slots) dispatch slots"
         + (if ($i.schedule | length) > 0 then ": all done by \($i.finish_p50 | hm), slow \($i.finish_slow | hm)" else "" end)
         + (if $i.on_schedule > 0 then " (\($i.on_schedule) running already counted above)" else "" end),
         (if ($i.not_scheduled | length) > 0
          then "    not scheduled: \($i.not_scheduled | length): " + ($i.not_scheduled | group_by(.why) | map("\(length) \(.[0].why)") | join(", "))
          else empty end) end),
    (if .queue != null then "  queued after this: \(.queue.rows) board rows (\(.queue.ready) ready to start), about \(.queue.phases) phases at the median \(.queue.phases_per_plan // "-") per plan" else empty end),
    ([(.schedule[] | . as $s | .phases[] | {t: .p50, slow, target: $s.target, name}),
      (.items.schedule // [] | .[] | {t: .p50, slow, target: "queue:\(.project)", name: .slug})] | sort_by(.t)) as $all
    | .made_epoch as $now | ($all | map(select(.t <= $now))) as $due
    | (if ($due | length) > 0 then "  due now, past their estimate: \($due | length) phases in \($due | map(.target) | unique | length) sessions" else empty end),
      "  next phases, in expected order:",
      ($all | map(select(.t > $now)) | .[:10][]
        | "    \(.t | hm)  (slow \(.slow | hm))  \(.target | sub("^[^/]*/"; ""))  \(.name | if length > 70 then .[:67] + "..." else . end)")' <<<"$fc"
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
  local v
  # bounded: a number, flag or timestamp
  v=$(progress_since "$(jq -r .made_epoch <<<"$b")" | jq -cs --slurpfile b <(printf '%s\n' "$b") --argjson t "$t" "$JQ_LIB"'vs($b[0]; $t)') || return 1
  if [ "$json" = 1 ]; then printf '%s\n' "$v"; return 0; fi
  jq -r "$JQ_LIB"'
    "vs baseline \(.label) (frozen \(.made_epoch | hm), \(.hours)h ago)",
    "  ticked: \(.ticked) of the \(.expected) phases expected by now (\(.expected_slow) at the slow end), \(.ticked_all) fleet-wide",
    "  sessions: " + ([("finished", "ahead", "on track", "behind", "gone") as $k | select(.states[$k] != null) | "\(.states[$k]) \($k)"] | join(", ")),
    "  scope: +\(.added) added to baseline plans, -\(.removed) removed, \(.new_plans) new plans in them, \(.started_since) sessions started since",
    "  inflow: \(.in_per_h)/h since against \(.in_per_h_frozen)/h when frozen, out \(.out_per_h)/h",
    (.sessions | map(select(.state == "behind")) | sort_by(-.min) | if length > 0 then "  behind:", (.[] | "    \(.target | sub("^[^/]*/"; "")): \(.ticked) of \(.expected) expected, \(.min)m past due on \(.next)") else empty end),
    (.sessions | map(select(.state == "ahead")) | sort_by(-.min) | if length > 0 then "  ahead:", (.[] | "    \(.target | sub("^[^/]*/"; "")): \(.ticked) of \(.expected) expected, \(.min)m early") else empty end)' <<<"$v"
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
  # bounded: a number, flag or timestamp; a numeric setting
  progress_since "$min" | jq -cs --slurpfile todo <(printf '%s\n' "$todo") --argjson t "$t" --argjson hz "$BENCH_FORECAST_HORIZON_H" "$JQ_LIB"'
    . as $p | $todo[] as $b | $p | forecast_score($b; $t; $hz)'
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
  if [ "$json" = 1 ]; then
    jq -cs --slurpfile a <(printf '%s\n' "$from") --slurpfile b <(printf '%s\n' "$to") --slurpfile hr <(printf '%s\n' "$hourly") "$JQ_LIB"'
      flow($a[0]; $b[0]) | if $hr[0] == 1 then . else del(.hourly) end' <(progress_cat)
    return
  fi
  jq -rs --slurpfile a <(printf '%s\n' "$from") --slurpfile b <(printf '%s\n' "$to") --slurpfile hr <(printf '%s\n' "$hourly") "$JQ_LIB"'
    flow($a[0]; $b[0]) as $f
    | "flow \($a[0] | hm) -> \($b[0] | hm) (\($f.hours | round1)h)",
      "  out: \($f.ticked) phases ticked (\($f.out_per_h)/h)",
      "  in:  \($f.in) phases (\($f.in_per_h)/h): \($f.started - $f.resumed_plans) plans started with \($f.started_open) open, \($f.added) added to running plans\(if $f.abandoned > 0 then ", less \($f.abandoned) abandoned" else "" end); \($f.removed) removed by rewrites",
      "  open: \($f.open_start) at start, \($f.open_end) at end\(if $f.dropped > 0 then "; \($f.dropped) left open by sessions that ended or switched plans" else "" end)",
      (if $f.abandoned > 0 then "  abandoned: \($f.abandoned) phases came in with plans that ended or were switched away from unfinished, kept out of in" else empty end),
      (if $f.resumed_plans > 0 then "  resumed: \($f.resumed) phases in \($f.resumed_plans) plans another session left, taken up again and not counted in again" else empty end),
      "  net: " + (($f.out_per_h - $f.net_in_per_h) as $d
        | if $d > 0 then "draining \($d | round2)/h" else "not draining (in \($f.net_in_per_h)/h, out \($f.out_per_h)/h)" end),
      ($f.by_project[] | "  \(.project): \(.ticked) out, \(.in) in, \(.removed) removed"),
      (if $hr[0] == 1 then ($f.hourly[] | "  \(.hour | hm)  +\(.in) -\(.removed) in, \(.ticked) out, scope \(.scope), done \(.done)") else empty end)
  ' <(progress_cat)
}

# epic_projects [project] -> one JSON line per project with its roadmap: {name, profile, dir, rm,
# ideas, briefs}, only the named one when given. A project whose roadmap cannot be read is left out
# and named on stderr.
epic_projects() {
  local stats name profile dir ideas briefs
  stats=$(bench_read $BENCH_PROJECTS_CMD 2>/dev/null | jq -ce --arg p "${1:-}" 'arrays | if $p == "" then . else map(select(.name == $p)) end') || return 1
  while IFS=$'\t' read -r name profile dir; do
    ideas=$(grep -c '^- \[ \]' "$dir/ideas.md" 2>/dev/null) || ideas=0
    briefs=$(for f in "$dir"/docs/briefs/*.md; do
        [ -f "$f" ] && jq -cn --arg f "$f" --arg e "$(brief_epic "$f")" '{file: $f, epic: $e}'
      done | jq -cs .)
    # the roadmap goes in on stdin: a big project's is past the length of one argument
    # bounded: a number, flag or timestamp
    $BENCH_ROADMAP_CMD "$name" --json 2>/dev/null \
      | jq -ce --arg n "$name" --arg p "$profile" --arg d "$dir" --argjson i "$ideas" --slurpfile b <(printf '%s\n' "$briefs") \
          'arrays | {name: $n, profile: $p, dir: $d, rm: ., ideas: $i, briefs: $b[0]}' \
      || say "epics: no roadmap for $name"
  done < <(jq -r '.[] | [.name, .profile // "", .dir // ""] | @tsv' <<<"$stats")
}

# epic_scores -> every epic score, oldest first (each project's outcomes/<p>/epics/scores.jsonl)
epic_scores() {
  local f
  for f in "$BENCH_OUTCOMES_DIR"/*/epics/scores.jsonl; do [ -s "$f" ] && cat "$f"; done
}

# epics_read_projects [project] -> epic_projects as one JSON array, nothing when the stats could not be read
epics_read_projects() { local out; out=$(epic_projects "${1:-}" | jq -cs .) && printf '%s\n' "$out"; }

# epics_read_items -> every queue item, done included, as one JSON array; nothing when the queue could not be read
epics_read_items() { local out; out=$(bench_read $BENCH_ALL_ITEMS_CMD 2>/dev/null | jq -cs .) && printf '%s\n' "$out"; }

# epics_read_forecast <now> -> the forecast's .items over the open queue items (an unread queue counts as
# none); null with no samples or when the forecast fails
epics_read_forecast() {
  local fc=null
  if has_progress; then
    fc=$(forecast_json "$1" "" "$(bench_read $BENCH_ALL_ITEMS_CMD 2>/dev/null | jq -c 'select(.state != "done")')" items | jq -c '.items') || fc=null
  fi
  printf '%s\n' "${fc:-null}"
}

# epics_json's keyed lookups, made once and not scanned per epic or per item: a scan per epic of every row and
# plan, and of every plan per active item, was most of the 1.3 s join over 335 epics and 655 plans (ar-7871).
# by_epic: rows or plans in -> {<epic>: [them]}; plan_files: plans in -> the set of their file names;
# unlinked_plans($plans; $PB): active items in -> the plans they name that no read plan is
EPICS_JQ='
def by_epic: reduce (.[] | select(.epic != null)) as $x ({}; .[$x.epic] += [$x]);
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
# every Prefix+p preview move (ar-1140).
epics_json() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads epics_json "$@"; return; }
  local t="$1" PAR PAR_PIDS pj items plans fc map=/dev/null
  par_open || return 1
  par_go pj epics_read_projects "${2:-}"
  par_go plans epic_plans
  par_go items epics_read_items
  # warms the forecast's three cached reads; without flock bench_read caches nothing, so it would run them twice
  if command -v flock >/dev/null; then
    par_go live bench_read live_now
    par_go slots queue_slots
    par_go pace bench_read progress_pace
  fi
  par_go fc epics_read_forecast "$t"
  par_wait
  pj=$(<"$PAR/pj")
  [ -n "$pj" ] || return 1
  if [ "$pj" = "[]" ]; then
    if [ -n "${2:-}" ]; then say "epics: no project $2: not listed, or its roadmap could not be read"
    else say "epics: no project could be read"; fi
    return 1
  fi
  items=$(<"$PAR/items")
  [ -n "$items" ] || { say "epics: the agent queue could not be read"; items='[]'; }
  plans=$(jq -cs . "$PAR/plans")
  fc=$(<"$PAR/fc")
  [ -r "$BENCH_PROJECT_MAP" ] && map=$BENCH_PROJECT_MAP
  # the big inputs go in as files: the projects alone are past the length of one argument
  # bounded: a number, flag or timestamp
  jq -cn --argjson t "$t" --slurpfile pj <(printf '%s\n' "$pj") --slurpfile items <(printf '%s\n' "$items") \
     --slurpfile plans <(printf '%s\n' "$plans") \
     --slurpfile fc <(printf '%s\n' "${fc:-null}") --slurpfile map "$map" --slurpfile base <(cat "$EPIC_BASELINES" 2>/dev/null) \
     --slurpfile sc <(epic_scores) "${CAL_ARGS[@]}" "$JQ_LIB$PLAN_ITEMS_JQ$EPICS_JQ"'
    ($map[0] // {}) as $map | $pj[0] as $pj | $items[0] as $items | $plans[0] as $plans
    | $fc[0] as $fc
    | ($base | group_by([.project, .epic]) | map({key: "\(.[0].project)/\(.[0].epic)",
        value: (sort_by(.made_epoch) | last + {n: length})}) | from_entries) as $B
    | ($sc | map({key: "\(.project)/\(.epic)", value: .}) | from_entries) as $S
    | ($sc | accuracy($minn; $lo; $hi) | INDEX(.basis)) as $acc
    | ($items | map(select((.row // "") | test(":"))) | group_by(.row) | map({key: .[0].row, value: .}) | from_entries) as $byrow
    | ($items | map(select(.state != "done"))) as $act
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
            | ($act | map(select(names_plan($pl.file))) | length) as $na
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
  ej=$(epics_json "$(now)" "$proj") || return 1
  if [ "$json" = 1 ]; then printf '%s\n' "$ej"; return 0; fi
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
