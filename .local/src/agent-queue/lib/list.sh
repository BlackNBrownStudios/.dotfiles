# shellcheck shell=bash
# agent-queue lib/list.sh: The read-only listings still bash (mix, stats and admission; list, next and show are Rust, src/queue/lists.rs) and the JSON views they read (items_json and item_json over the items engine src/queue/items.rs, snap_json, collect). The store core (lock, find, states, moves) is Rust, called through lib/core.sh.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# mix [--json] -> each class of service (AQ_CLASSES, on or off): its share, its `projects` (fleet-dispatch's
# project floor reads them), its runnable items (queued,
# no hold: what admission counts), its items started in window_days (class_started, what the mix
# balances on) and that as a percent of every class's, and `starved`, each class with runnable items
# and none started in starve_days. fleet-bench pipeline shows it; `pipeline --check mix` trips on a starved class.
cmd_mix() {
  local json='' cfg q s out
  _settings_ready 2>/dev/null || true   # in this shell, so the $(class_cfg) subshells inherit the table (agent-queue loads settings lazily)
  case "${1:-}" in --json) json=1 ;; '') ;; *) die "unknown option: $1" ;; esac
  cfg="$(class_cfg --mix)" || die "$AQ_CLASSES has no class list, a window_days or starve_days that is not whole days inside the window, a lag_places that is not a number of 0 or more, or a class min_live that is not a whole number of 0 or more"
  q="$(snap_json "$CLASS_JQ $cfg"' as $cfg | class_index($cfg.classes) as $ix | [.[] | select(.hold == null) | class_of($ix)]
    | group_by(.) | map({(.[0]): length}) | add // {}' queued)" || die "the queue could not be read"
  s="$(class_started "$cfg")" || die "the started items could not be read"
  # bounded: one config object, a few KB
  out="$(jq -nc --argjson cfg "$cfg" --slurpfile q <(printf '%s\n' "$q") --slurpfile s <(printf '%s\n' "$s") '([$s[0].window[]] | add // 0) as $total
    | {on: ($cfg.on == true), window_days: ($cfg.window_days // 7), starve_days: ($cfg.starve_days // 3),
       classes: [$cfg.classes[] | .name as $n
         | {name: $n, share: (.share // 0), projects: (.projects // []), runnable: ($q[0][$n] // 0), live: ($s[0].live[$n] // 0), min_live: (.min_live // 0), started: ($s[0].window[$n] // 0), recent: ($s[0].recent[$n] // 0),
            pct: (if $total > 0 then ($s[0].window[$n] // 0) * 100 / $total | round else null end)}]}
    | .starved = [.classes[] | select(.runnable > 0 and .recent == 0) | .name]')"
  [ -z "$json" ] || { printf '%s\n' "$out"; return 0; }
  jq -r 'def r($w): tostring | " " * ($w - length) + .;
    "mix (\(if .on then "on" else "off" end)): items started in \(.window_days)d against each class share",
    "class        share  started    pct  runnable  started \(.starve_days)d  live/min",
    (.classes[] | "\(.name + "          " | .[0:10]) \("\(.share)%" | r(7)) \(.started | r(8)) \(if .pct == null then "-" else "\(.pct)%" end | r(6)) \(.runnable | r(9)) \(.recent | r(10))  \(if .min_live > 0 then "\(.live)/\(.min_live)" else "\(.live)" end | r(8))"),
    (if (.starved | length) > 0 then "starved: \(.starved | join(", ")) (runnable, none started in \(.starve_days)d)" else "starved: none" end)' <<<"$out"
}

# cmd_stats: --fix-since <epoch> is a Sentinel watch's fix watermark (0 for none): chain.h24 counts from the later of it and
# 24h ago, so a fixed chain-lag red stops counting the handoffs whose successor started before the fix (ar-9864).
cmd_stats() {
  local json="" flow=false since flows=null fix=0 stats
  since="$(since_day 7)"
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --flow) flow=true; shift ;;  # per local day from the chain record (flow_steps); day-log reads it
      --since) since="$(since_day "${2:?}")" || exit 1; shift 2 ;;
      --fix-since) [[ "${2:-}" =~ ^[0-9]+$ ]] || die "--fix-since takes an epoch"; fix=$2; shift 2 ;;
      *) die "unknown option: $1" ;;
    esac
  done
  [ "$flow" = false ] || flows="$(flow_steps "$since")" || exit 1
  # shellcheck disable=SC2086 # bounded: fix is one epoch
  stats="$(snap_json . $ACTIVE done --since "$since" | jq -c --arg since "$since" --argjson fix "$fix" --slurpfile flow <(printf '%s\n' "$flows") '
    def mins($a; $b): if $a and $b then ((($b | fromdateiso8601) - ($a | fromdateiso8601)) / 60 | floor) else empty end;
    def median: sort | if length == 0 then null else .[length / 2 | floor] end;
    def p90: sort | if length == 0 then null else .[(length * 0.9 | ceil) - 1] end;
    def age: ((now - (. | fromdateiso8601)) / 60 | floor);
    # Wait runs from ready (src/queue/items.rs), so a deliberate hold is not read as dispatch latency. A
    # `--running` or plan item starts the minute it is added; counting its 0 hid every real wait.
    def waits: [.[] | mins(.ready; .started)];
    def waited: waits | map(select(. > 0));
    # A hold_reason line by its first word: "after x", "at:HH:MM", "pr:o/r#N not merged",
    # "nightly:repo (..)".
    def hold_kind: split(" ")[0] | split(":")[0];
    def source: (.from // "human") | split(":")[0];
    def count_by(f): group_by(f) | map({key: (.[0] | f), value: length}) | from_entries;
    def has_pr: (.pr // "") != "";
    def to_pr: [.[] | select(has_pr) | mins(.queued; .finished)] | median;
    def outcomes: {done: length, ok: map(select(.status == "ok")) | length,
      failed: map(select(.status == "failed")) | length, cancelled: map(select(.status == "cancelled")) | length,
      prs: map(select(has_pr)) | length, wait_minutes_median: (waited | median),
      to_pr_minutes_median: to_pr};
    def group(f): group_by(f) | map({key: (.[0] | f), value: outcomes}) | from_entries;
    def spread: {n: length, p50: median, p90: p90};
    # Chain handoff: an item with an after: key goes from the finish of its predecessor (ready) to its start.
    # 0 is a real answer (the next phase started at once), so unlike waits it is counted.
    # An item gated by an event too (ask, pr, nightly, rbw, hold) is left out: its ready time is not recorded.
    # A restart (a `requeued` stamp) is no handoff: its handoff is its first start (first_started, from
    # first_ready), and its wait since the requeue is a retry, which waits counts. One requeued before
    # first_started was kept is left out. Read as a handoff, a land retry 16h after its first start read
    # 78m and tripped chain-lag (ar-4436, 2026-11-25).
    def handoffs: [.[] | select((.after // "") != "" and ((.tags // "") | test("(^| )(ask|pr|nightly|rbw|hold):") | not))
      | if (.requeued // "") == "" then {p: (.priority // "high"), m: mins(.ready; .started), at: .started}
        elif (.first_started // "") != "" then {p: (.priority // "high"), m: mins(.first_ready; .first_started), at: .first_started}
        else empty end
      | select(.m != null)];
    def by_priority: group_by(.p) | map({key: .[0].p, value: ([.[].m] | spread)}) | from_entries;
    (map(select(.state == "done"))) as $done
    | (map(select(.state == "queued"))) as $queued
    # An item with no queued: stamp is named, never a bare "strptime/1 requires string inputs" (ar-1405).
    | ($queued | map(select(.hold == null and (.outside_hold // "") == "") | {slug, project, minutes: (if (.queued | type) == "string" then .queued | age
        else error("queued item \(.slug // .file) has no queued: stamp") end)}) | sort_by(-.minutes)) as $runnable
    | {since: $since,
       active: (map(select(.state != "done")) | count_by(.state)),
       done: ($done | count_by(.status // "unknown")),
       wait_minutes_median: (waited | median),
       wait_minutes_p90: (waited | p90),
       started_at_once: (waits | map(select(. == 0)) | length),
       chain: {by_priority: (handoffs | by_priority),
         h24: (([now - 86400, $fix] | max) as $from | handoffs | map(select((.at | fromdateiso8601) >= $from)) | by_priority)},
       sitting: {queued: ($queued | length), runnable: ($runnable | length),
         held: ($queued | map(select(.hold or (.outside_hold // "") != "")) | length),
         held_by: ($queued | map(select(.hold or (.outside_hold // "") != "") | .hold //= .outside_hold) | count_by(.hold | hold_kind)),
         runnable_age_minutes_median: ($runnable | map(.minutes) | median),
         oldest_runnable: $runnable[:3]},
       added_per_day: (map(select((.queued // "")[:10] >= $since)) | count_by(.queued[:10])),
       # Flow over the last hours, for throughput and a drain trend: added by queued, started by
       # started, done by finished (failed is the part of done that failed).
       recent: (. as $all | [1, 6, 24] | map(. as $h | (now - $h * 3600) as $t
         | def since(f): map(select((f // "") != "" and (f | fromdateiso8601) >= $t));
           ($done | since(.finished)) as $fin
         | {("done_\($h)h"): ($fin | length), ("failed_\($h)h"): ($fin | map(select(.status == "failed")) | length),
            ("started_\($h)h"): ($all | since(.started) | length),
            ("added_\($h)h"): ($all | since(.queued) | length)}) | add
         # Finished ok since local midnight, the day day-log keeps, one count per slug: shipped is an
         # outcome landed, checks the rest (a watch or alert that cleared). queue::done_today in
         # hub-core is the same rule for the cards; failed and cancelled count in neither.
         | ($done | map(select(.status == "ok" and (.finished // "") != ""
             and (.finished | fromdateiso8601 | strflocaltime("%F")) == (now | strflocaltime("%F"))))) as $ok
         | ([$ok[] | select(.outcome == "landed") | .slug] | unique) as $shipped
         | . + {shipped_today: ($shipped | length),
                checks_today: ([$ok[].slug | select(IN($shipped[]) | not)] | unique | length)}),
       run_minutes_median: ([$done[] | mins(.started; .finished)] | median),
       to_pr_minutes_median: ($done | to_pr),
       per_day: ($done | count_by((.finished // "")[:10])),
       # Per local day, the day day-log keeps, from the chain record (flow_steps).
       flow: $flow[0],
       by_project: ($done | group(.project)),
       by_source: ($done | group(source)),
       by_end: ($done | map(select((.end_reason // "") != "")) | count_by(.end_reason)),
       done_by_tag: ([$done[] | (.tags // "" | split(" ") | map(select(. != ""))[]) as $t | {t: $t}] | count_by(.t))}')" || exit 1
  if [ -n "$json" ]; then printf '%s\n' "$stats"; return 0; fi
  # bounded: one rank per priority level
  jq -r --argjson rank "$PRIO_RANK_JSON" 'def dur: if . == null then "-" elif . >= 120 then "\(. / 60 | floor)h" else "\(.)m" end;
    def pairs: to_entries | map("\(.key) \(.value)") | join(", ");
    def chain_line: if . == {} then "none" else to_entries | sort_by(.key | $rank[.] // ($rank | length))
      | map("\(.key) \(.value.p50)/\(.value.p90) (\(.value.n))") | join(", ") end;
    "since \(.since)",
    "active:  \(.active | pairs | if . == "" then "none" else . end)",
    "done:    \(.done | pairs | if . == "" then "none" else . end)",
    "wait:    median \(.wait_minutes_median // "-") min, p90 \(.wait_minutes_p90 // "-") min from ready to started, \(.started_at_once) started at once and not counted",
    "chain:   handoff p50/p90 min from the predecessor'"'"'s finish to the start (n): \(.chain.by_priority | chain_line); last 24h: \(.chain.h24 | chain_line)",
    (.sitting | "sitting: \(.runnable) can start, oldest \(.oldest_runnable[0].minutes | dur)"
      + (if .runnable > 0 then " (\(.oldest_runnable[0].slug)), median \(.runnable_age_minutes_median | dur)" else "" end)
      + "; \(.held) held" + (if .held > 0 then " (\(.held_by | pairs))" else "" end)),
    "added:   \(.added_per_day | pairs)",
    "run:     median \(.run_minutes_median // "-") min from started to finished",
    "to PR:   median \(.to_pr_minutes_median // "-") min from queued to finished with a PR",
    "per day: \(.per_day | to_entries | map("\(.key) \(.value)") | join(", "))",
    "project: \(.by_project | to_entries | map("\(.key) \(.value.done) (\(.value.prs) PR)") | join(", "))",
    "source:  \(.by_source | to_entries | map("\(.key) \(.value.done) (\(.value.prs) PR)") | join(", "))",
    (if .by_end == {} then empty else "ends:    \(.by_end | pairs)" end)' <<<"$stats"
}

# items_call <own> <op> <arg>... -- an items op of the store core (src/queue/items.rs) with the hold world (hold_call).
# <own> is 1 when the calling shell holds the shared lock itself (items_own, read before any pipe or $(...) forks):
# the op then gets fd 8 and lets the lock go once the active files are read (--unlock-fd), before done/ and the
# hold probes, since the lock covers the active states alone and a writer gives up after LOCK_WAIT (ar-5532). Any
# other caller's fd 8 is closed, as hold_run closes it. Exit 1 is the op's no (item-one: no item); any other
# failure stops the command (store_rc).
items_call() {
  local own="$1"; shift
  if [ -n "$own" ]; then hold_call "$@" --unlock-fd 8 || store_rc $?; else hold_call "$@" 8>&- || store_rc $?; fi
}

# items_own -> sets the caller's own to 1 when this shell, not a subshell of it, holds the shared lock (lock_read
# sets AQ_LOCK_PID), else empty. Let go from a subshell's copy of fd 8, the lock would be gone under a caller that
# still reads by it. A variable, not stdout: a $(...) is a subshell, whose BASHPID is never the lock's.
items_own() { own=""; [ "${AQ_HELD-}" != shared ] || [ "${AQ_LOCK_PID-}" != "$BASHPID" ] || own=1; }

# items_json [--brief] [--rows | --heads <keys>] [--order <words> ...] <jq filter> <file>... -> these items as one JSON array through the
# filter: the store's item-list (src/queue/items.rs), which reads every listed file once and asks every queued
# item's hold in one evaluation. --brief cuts each task to its first line, its plan-phase lines and its last
# Blocked heading and derives everything else as a full listing does (ar-9435). --rows derives no hold or
# weight, for a writer that reads header keys, state, file and task alone (collect_rows). --heads <keys> reads
# the header alone and keeps those keys, deriving only `by` and `row` when named (class_started, list --keys;
# ar-7521). Each --order, --classes, --age-step, --age-now, --mix-cache, --feed, --states, --date or --since <value> that follows goes to
# item-list as it is (snap_json --order); --states <words> lists those states' files itself, so no file is named. The lock is let go by the op, or here when it never got it.
items_json() {
  local args=() rc own
  items_own
  [ "$1" != --brief ] || { args+=(--brief); shift; }
  case "$1" in
    --rows) args+=(--bare); shift ;;
    --heads) args+=(--heads "${2:?}"); shift 2 ;;
  esac
  while :; do
    case "${1-}" in --order | --classes | --age-step | --age-now | --mix-cache | --feed | --states | --date | --since) args+=("$1" "$2"); shift 2 ;; *) break ;; esac
  done
  local filter="$1"
  shift
  if [[ " ${args[*]} " == *" --states "* ]]; then
    items_call "$own" item-list "${args[@]}" </dev/null | jq -c "$filter"
  else
    [ $# -gt 0 ] || { unlock_read; jq -nc "[] | $filter"; return; }
    printf '%s\n' "$@" | items_call "$own" item-list "${args[@]}" | jq -c "$filter"
  fi
  rc=$?
  unlock_read
  return "$rc"
}

# item_json <file> [<var>] -> that item as one JSON object (the store's item-one), on stdout or, given a var, into
# it; exit 1 when the file is no item. A caller under the shared lock that wants the object in a variable passes
# the var: in a $(...) the op is the subshell's, which cannot let this shell's lock go, and the caller held
# the lock through every hold the item derives (show --points held it through notes board, ar-5532).
item_json() {
  local out own
  items_own
  out="$(items_call "$own" item-one "$1")" || { unlock_read; return 1; }
  unlock_read
  if [ -n "${2-}" ]; then printf -v "$2" '%s' "$out"; else printf '%s\n' "$out"; fi
}

# class_cfg [--mix] -> AQ_CLASSES on one line: a class list, a window_days of whole days (default 7)
# a lag_places, when set, of a number not below 0, and a min_live per class, when set, of a whole number not below 0. Plain, it is the order's config and needs
# `on: true`; --mix (agent-queue mix) takes it on or off and also needs a starve_days of whole days
# (default 3) inside the window. Only mix checks starve_days, so
# a bad watch setting never turns the order off. Any other file fails, printing nothing (a file that is not
# JSON: jq's error). `on` is the setting classes.on: the file's value, or a live `settings set classes.on` laid
# over it (settings_json_overlay), whose malformed row fails it too, named on stderr.
class_cfg() {
  local doc
  [ -r "$AQ_CLASSES" ] && doc=$(settings_json_overlay classes "$AQ_CLASSES") || return 1
  # bounded: the literal true or false
  jq -ce --argjson mix "$([ "${1:-}" = --mix ] && echo true || echo false)" 'def days: type == "number" and . >= 1 and . == floor;
    select(($mix or .on == true) and (.classes | type) == "array" and (.classes | length) > 0 and (.window_days // 7 | days)
      and (.lag_places == null or (.lag_places | type == "number" and . >= 0))
      and all(.classes[]; .min_live == null or (.min_live | type == "number" and . >= 0 and . == floor))
      and (($mix | not) or ((.starve_days // 3 | days) and (.starve_days // 3) <= (.window_days // 7))))' \
    <<<"$doc" 2>/dev/null
}

# class_started <cfg> -> started_counts (STARTED_JQ) over each class's started items that closed in the last
# window_days or are still running or in review (the mix's count, so a class that just started one
# is not picked again as if it had not). It reads without the lock: an item moves between states by a rename
# and a write rewrites it by one, so a race miscounts one item at worst, and a second lock wait per listing
# would double every list's wait under load (a held lock made each 10 s on 2026-11-18).
class_started() {
  local cfg=$1
  items_json --heads "$CLASS_KEYS $STARTED_KEYS" --states "done running review" --since "$(window_day "$cfg")" \
    "$CLASS_JQ $STARTED_JQ $cfg"' as $cfg | started_counts($cfg)'
}

# window_day <cfg> -> the first day of the mix window: window_days back, today counting as one.
window_day() { since_day "$(($(jq -r '.window_days // 7' <<<"$1") - 1))"; }

# snap_json [--brief] [--order] [--rows | --heads <keys>] <jq filter> <states...> [--date D] [--since D] -> items_json of those
# states. With no lock held it takes the shared one for the listing and the read alone (items_json lets it go), so
# it runs where it reads: a $(...) cannot let go of a lock its parent holds. --order puts them in queue order
# before the filter (item-list --order, src/queue/order.rs): rank, each row's board priority, aging by AQ_AGE_STEP from AQ_AGE_NOW or the wall clock, and, when the states
# hold queued, the class mix over class_cfg, read before the lock as the mix has always read it.
snap_json() {
  local rows="" brief="" heads="" order="" cfg="" ord=() filter states=() days=() a
  [ "$1" != --brief ] || { brief=--brief; shift; }
  [ "$1" != --order ] || { order=1; shift; }
  [ "$1" != --rows ] || { rows=--rows; shift; }
  [ "$1" != --heads ] || { heads="$2"; shift 2; }
  filter="$1"
  shift
  if [ -n "$order" ]; then
    ord=(--order "$*" --age-step "$AQ_AGE_STEP" --mix-cache "$AQ_MIX_CACHE")
    [ -z "$AQ_AGE_NOW" ] || ord+=(--age-now "$AQ_AGE_NOW")
    [[ " $* " != *" queued "* ]] || cfg="$(class_cfg)" || cfg=""
    [ -z "$cfg" ] || ord+=(--classes "$cfg")
  fi
  while [ $# -gt 0 ]; do
    a=$1
    case "$a" in --date | --since) days+=("$a" "$2"); shift 2 ;; *) states+=("$a"); shift ;; esac
  done
  [ -n "${AQ_HELD-}" ] || lock_read
  if [ -n "$heads" ]; then items_json --heads "$heads" --states "${states[*]}" "${days[@]}" "$filter"; else items_json $brief $rows "${ord[@]}" --states "${states[*]}" "${days[@]}" "$filter"; fi
}

# collect <states...> [--date D] [--since D] -> a JSON array of items, in queue order.
collect() { snap_json --order . "$@"; }

# collect_rows <states...> -> collect for a writer that reads only an item's slug, row and plan
# under the exclusive lock (link_row, add_plan): no hold, weight, ready or order is
# derived, which asked gh, rbw and asks for every queued item, about 2.5 s on 611 items (ar-2544).
collect_rows() { snap_json --rows . "$@"; }

# admission [--json|--exemptions] -> the queued items that can start now (no hold: one held on its after: or tags
# counts once that clears), the adds sent to the board (the board-only rule, and those that wait on a board gate)
# in the last queue.AQ_HELD_DAYS days, each counted once however often its filer retried, and the land steps let in
# as work under way (underway_7d, land_step): admit.rs counts. --exemptions prints the exemption table
# (admission.json, the only list of what skips a check, QUEUE.md "Admission") instead.
cmd_admission() {
  local r
  _settings_ready 2>/dev/null || true
  case "${1:-}" in --json | '') ;; --exemptions) aq_store admission-rows || store_rc $?; return ;; *) die "unknown option: $1" ;; esac
  r="$(snap_json '[.[] | select(.hold == null)] | length' queued)" || die "the queue could not be read"
  admit_run admission --runnable "$r" --days "$(held_days_setting)" --log "$AQ_ADMISSION_LOG" ${1:+--json}
}

# cmd_overlaps [--self <slug>]... <row id>... -> `<id><TAB><slug><TAB><state><TAB><sessions>` for each row id an
# active item works (`row:`, any board) or takes (`takes:`): what `notes ptask add` asks of the rows a new row is
# like, to report the overlap (notes project_tasks/overlap.rs, ar-7421). Never an overlap: a --self item or
# AQ_OVERLAP_SELF (the item filing, file_story), and any item of their plan or of AQ_OVERLAP_PLAN (the plan of an
# add --plan phase filing, which file_story passes on, as this process unsets AQ_ITEM_PLAN): one plan's phases
# share words by design. Reads only; a queue it cannot read exits non-zero, which notes warns on.
cmd_overlaps() {
  local self=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --self) [ -n "${2-}" ] || die "usage: agent-queue overlaps [--self <slug>]... <row id>..."; self+=("$2"); shift 2 ;;
      *) break ;;
    esac
  done
  [ $# -gt 0 ] || die "usage: agent-queue overlaps [--self <slug>]... <row id>..."
  [ -z "${AQ_OVERLAP_SELF:-}" ] || self+=("$AQ_OVERLAP_SELF")
  aq_store overlaps ${AQ_HELD:+--held} --self "${self[*]-}" --own-plan "${AQ_OVERLAP_PLAN:-}" "$@" || store_rc $?
}

# cmd_owner_check [--self <slug>] [--cause <id>] [--pr <owner>/<repo>#<N>] [--row <board>:<id>]... -> the first live
# item other than --self that owns the cause (its cause: tag), the PR or one of the rows, as
# `<what><TAB><slug><TAB><state><TAB><session>`, exit 3; no owner, exit 0. The board door asks it for an automated
# filing that carries a cause or a PR and refuses the filing on 3, so one red or one PR has one live item and no
# second row (notes project_tasks/intake.rs, ar-9810). Reads only; a queue it cannot read exits 1, which notes warns on.
cmd_owner_check() {
  local usage="usage: agent-queue owner-check [--self <slug>] [--cause <id>] [--pr <owner>/<repo>#<N>] [--row <board>:<id>]..."
  local self='' asks=() i own
  while [ $# -gt 0 ]; do
    [ -n "${2-}" ] || die "$usage"
    case "$1" in
      --self) self="$2" ;;
      --cause) asks+=(cause "cause:${2#cause:}") ;;
      --pr) [[ "$2" =~ ^[^/[:space:]]+/[^/#[:space:]]+#[0-9]+$ ]] || die "--pr takes <owner>/<repo>#<N>, not $2"; asks+=(pr "$2") ;;
      --row) [[ "$2" == ?*:?* ]] || die "--row takes <board>:<id>, not $2"; asks+=(row "$2") ;;
      *) die "$usage" ;;
    esac
    shift 2
  done
  [ ${#asks[@]} -gt 0 ] || die "$usage"
  for ((i = 0; i < ${#asks[@]}; i += 2)); do
    own="$(live_owner "${asks[i]}" "${asks[i + 1]}" "$self")" || exit 1
    [ -n "$own" ] || continue
    printf '%s\t%s\n' "${asks[i + 1]}" "${own%%$'\n'*}"
    exit 3
  done
}
