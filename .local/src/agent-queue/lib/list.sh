# shellcheck shell=bash
# agent-queue lib/list.sh: The read-only listings: list, next, show, mine, mix, ask-holds, human-work and stats.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# mix [--json] -> each class of service (AQ_CLASSES, on or off): its share, its `projects` (fleet-dispatch's
# project floor reads them), its runnable items (queued,
# no hold: what admission counts), its items started in window_days (class_started, what the mix
# balances on) and that as a percent of every class's, and `starved`, each class with runnable items
# and none started in starve_days. fleet-bench pipeline shows it; `pipeline --check mix` trips on a starved class.
cmd_mix() {
  local json='' cfg q s out
  case "${1:-}" in --json) json=1 ;; '') ;; *) die "unknown option: $1" ;; esac
  cfg="$(class_cfg --mix)" || die "$AQ_CLASSES has no class list, a window_days or starve_days that is not whole days inside the window, a lag_places that is not a number of 0 or more, or a class min_live that is not a whole number of 0 or more"
  q="$(snap_json "$CLASS_JQ $cfg"' as $cfg | [.[] | select(.hold == null) | class_of($cfg.classes)]
    | group_by(.) | map({(.[0]): length}) | add // {}' queued)" || die "the queue could not be read"
  s="$(class_started "$cfg")" || die "the started items could not be read"
  out="$(jq -nc --argjson cfg "$cfg" --argjson q "$q" --argjson s "$s" '([$s.window[]] | add // 0) as $total
    | {on: ($cfg.on == true), window_days: ($cfg.window_days // 7), starve_days: ($cfg.starve_days // 3),
       classes: [$cfg.classes[] | .name as $n
         | {name: $n, share: (.share // 0), projects: (.projects // []), runnable: ($q[$n] // 0), live: ($s.live[$n] // 0), min_live: (.min_live // 0), started: ($s.window[$n] // 0), recent: ($s.recent[$n] // 0),
            pct: (if $total > 0 then ($s.window[$n] // 0) * 100 / $total | round else null end)}]}
    | .starved = [.classes[] | select(.runnable > 0 and .recent == 0) | .name]')"
  [ -z "$json" ] || { printf '%s\n' "$out"; return 0; }
  jq -r 'def r($w): tostring | " " * ($w - length) + .;
    "mix (\(if .on then "on" else "off" end)): items started in \(.window_days)d against each class share",
    "class        share  started    pct  runnable  started \(.starve_days)d  live/min",
    (.classes[] | "\(.name + "          " | .[0:10]) \("\(.share)%" | r(7)) \(.started | r(8)) \(if .pct == null then "-" else "\(.pct)%" end | r(6)) \(.runnable | r(9)) \(.recent | r(10))  \(if .min_live > 0 then "\(.live)/\(.min_live)" else "\(.live)" end | r(8))"),
    (if (.starved | length) > 0 then "starved: \(.starved | join(", ")) (runnable, none started in \(.starve_days)d)" else "starved: none" end)' <<<"$out"
}

cmd_list() {
  local json="" state=active date="" since="" points=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --points) points=1; shift ;;
      --state) state="${2:?}"; shift 2 ;;
      --date) date="${2:?}"; shift 2 ;;
      --since) since="$(since_day "${2:?}")" || exit 1; shift 2 ;;
      *) die "unknown option: $1" ;;
    esac
  done
  local states
  case "$state" in
    active) states="waiting review running queued" ;;
    all) states="waiting review running queued done" ;;
    queued | running | waiting | review | done) states="$state" ;;
    *) die "--state is queued, running, waiting, review, done, active or all" ;;
  esac
  # shellcheck disable=SC2086
  # A queue that cannot be read is a failure, never an empty list: a reader that acts on what is
  # missing (plans_orphaned) would read every item as gone.
  local items; items="$(collect $states ${date:+--date "$date"} ${since:+--since "$since"})" || die "could not read the queue"
  [ -n "$points" ] || [ -n "$json" ] || points=1
  [ -z "$points" ] || items="$(sizing_join "$items")"
  if [ -n "$json" ]; then
    jq -c '.[]' <<<"$items"
    return 0
  fi
  [ "$(jq length <<<"$items")" -gt 0 ] || { echo "queue: nothing ${state/active/queued, running, waiting or review}"; return 0; }
  # Grouped by state in this order, queue order inside each group.
  jq -r '(["waiting","review","running","queued","done"]) as $o
    | sort_by(.state as $s | $o | index($s)) | .[]
    | [.state, .priority, .slug, .project, .mode,
       (.hold // .status // .session // ""), (.tags // ""), .from,
       (if .size and .points then "\(.size)/\(.points)" else (.size // "") end)] | map(if . == "" then "-" else . end) | @tsv' <<<"$items"
}

cmd_next() {
  local items
  items="$(collect queued | jq -c '[.[] | select(.hold == null)] | first // empty')" || die "could not read the queue"
  [ -n "$items" ] || return 1
  if [ "${1:-}" = --json ]; then printf '%s\n' "$items"; else jq -r .file <<<"$items"; fi
}

cmd_show() {
  local slug="${1:?usage: agent-queue show <slug>}" f
  # An active plan item reads phases: where its lines sit now: that write takes the lock, then the read shares it.
  if [ -d "$AQ_DIR" ] && f="$(find_item "$slug")" && [ -n "$f" ] && [ -n "$(fm_get "$f" phase_keys)" ]; then
    [ -n "${AQ_LOCKED-}" ] || lock
    f="$(find_item "$slug")" || f=''
    [ -z "$f" ] || phases_resolve "$f"
    [ -n "${AQ_LOCKED-}" ] || unlock
  fi
  lock_read
  f="$(find_item "$slug" any)"; [ -n "$f" ] || die "no item: $slug"
  if [ "${2:-}" = --json ] && [ "${3:-}" = --points ]; then sizing_join "[$(item_json "$f")]" | jq -c '.[0]'; return 0; fi
  if [ "${2:-}" = --json ]; then item_json "$f"; return; fi
  printf 'state: %s\nfile: %s\n' "$(state_of "$f")" "$f"
  cat -- "$f"
}

# The item this session is working, so agent-land can close it with no slug: exit 1 when none,
# 2 when more than one (pass the slug). The Claude session id decides first: an item lists every
# session that worked it (`sessions:`), whatever window it ran in. Without one, the tmux session,
# and only a running item: a hub session hosts many conversations, and a waiting item of an
# earlier one is not this one's (2026-11-05 a land closed c1103's waiting item that way).
# --sid asks of that Claude session alone, with no tmux fallback.
cmd_mine() {
  local session='' sid only=0 newest=0 slugs files last
  while [ $# -gt 0 ]; do
    case "$1" in
      --session) session="${2:?--session needs a value}"; shift 2 ;;
      --sid) sid="${2:?--sid needs a value}" only=1; shift 2 ;;
      --newest) newest=1; shift ;;
      *) die "usage: agent-queue mine [--session s | --sid id] [--newest]" ;;
    esac
  done
  [ "$only" -eq 1 ] || sid="$(claude_sid)" || sid=""
  # One read answers both asks, so they see the queue at one moment; none when neither is asked.
  local items=""
  if [ -z "$session" ] && [ -n "$sid" ]; then
    items="$(collect running waiting review)" || die "could not read the queue"
    slugs="$(jq -r --arg s "$sid" '.[] | select((.sessions // "") | split(" ") | index($s)) | .slug' <<<"$items")" ||
      die "could not read the queue"
  fi
  [ "$only" -eq 0 ] || [ -n "${slugs:-}" ] || return 1
  if [ -z "${slugs:-}" ]; then
    [ -n "$session" ] || session="$(own_session)" || { [ -n "$sid" ] && return 1; die "not in tmux: pass --session <server>:<session>"; }
    [ -n "$items" ] || items="$(collect running waiting review)" || die "could not read the queue"
    slugs="$(jq -r --arg s "$session" '.[] | select(.state == "running" and .session == $s) | .slug' <<<"$items")" || die "could not read the queue"
  fi
  [ -n "$slugs" ] || return 1
  if [ "$(wc -l <<<"$slugs")" -gt 1 ]; then
    if [ "$newest" -eq 0 ]; then
      echo "agent-queue: more than one item is this session's: $(tr '\n' ' ' <<<"$slugs")" >&2
      return 2
    fi
    # --newest (a resume): a running item before a waiting or review one, whose header a PR poller
    # may rewrite; among those, the one updated last, since every header write rewrites its file.
    files="$(jq -r --arg l "$slugs" '[.[] | select(.slug as $x | $l | split("\n") | index([$x]))] |
      (map(select(.state == "running")) | select(length > 0)) // . | .[].file' <<<"$items")" ||
      die "could not read the queue"
    last="$(xargs -rd '\n' sh -c 'find "$@" -maxdepth 0 -printf "%T@\t%p\n"' find <<<"$files" | LC_ALL=C sort -n | tail -n 1 | cut -f2-)"
    slugs="$(jq -r --arg f "$last" 'first(.[] | select(.file == $f) | .slug) // empty' <<<"$items")"
    [ -n "$slugs" ] || die "could not read the queue"
  fi
  printf '%s\n' "$slugs"
}

# ask-holds [<id>] -- each active item held on an ask, `<slug><TAB><ask id><TAB><options>` (options
# `+`-joined as the tag has them, empty for any answer), from the header's slug and tags lines alone.
# Why: agent-ask asks this on every card and answer, and `list --json` builds every item's whole
# record for it, 1.7 s against a few ms (2026-11-13). A board row gated #ask/<id>[/<option>...] is held
# on it the same way, `<row id><TAB><ask id><TAB><options>`: the work waits there, not in the queue
# (cmd_add), and agent-ask's guards (no closer cancels it, an answer starts a dispatch pass) read
# both. A board that cannot be read lists the items alone.
cmd_ask_holds() {
  local id="${1:-}" FILES=()
  if command -v notes >/dev/null; then
    notes board --json 2>/dev/null | jq -r --arg id "$id" "$ROW_TAGS_JQ"'.rows[]? | select(.state == "open" or .state == "doing") | .id as $r
      | row_tags[] | select(startswith("ask/")) | .[4:] | split("/") | select($id == "" or .[0] == $id)
      | [$r, .[0], (.[1:] | join("+"))] | @tsv' 2>/dev/null
  fi
  lock_read
  list_files waiting review running queued
  ((${#FILES[@]})) || return 0
  awk -v id="$id" -v OFS='\t' '
    function flush(  n, i, t, a) {
      if (slug == "") return
      n = split(tags, t, " ")
      for (i = 1; i <= n; i++) {
        if (substr(t[i], 1, 4) != "ask:") continue
        split(substr(t[i], 5), a, "=")
        if (id == "" || a[1] == id) print slug, a[1], a[2]
      }
    }
    FNR == 1 { flush(); slug = ""; tags = ""; head = 1 }
    !head { next }
    $0 == "---" { head = 0; next }
    /^slug: / { slug = substr($0, 7) }
    /^tags: / { tags = substr($0, 7) }
    END { flush() }' "${FILES[@]}"
}

# resume_takes <command line> [inner] -> "<verb><TAB><slug><TAB><flag>" for each agent-queue cancel, return
# or move the line runs, flag `drop` for a return --drop and `cancelled` for a move --status cancelled; the
# slug is the first word after the verb that is not a flag. Its words are read as a shell reads them
# (xargs: quotes, never an expansion), else split on blanks when its quotes do not pair (a prompt's
# "don't"); &&, || and ; end one command, spaced or not, and | does when spaced. A quoted word that runs
# agent-queue (bash -c '...') is read once more, so the command inside it counts.
resume_takes() {
  local line out i j verb slug flag w2
  local -a w=()
  line="$(sed 's/&&/ \&\& /g; s/||/ || /g; s/;/ ; /g' <<<"$1")"
  out="$(xargs printf '%s\n' <<<"$line" 2>/dev/null)" || out="$(tr -s '[:space:]' '\n' <<<"$line")"
  while IFS= read -r w2; do
    if [ -z "${2:-}" ] && [[ "$w2" == *agent-queue*[[:space:]]* ]]; then resume_takes "$w2" inner; else w+=("$w2"); fi
  done <<<"$out"
  for ((i = 0; i < ${#w[@]}; i++)); do
    [ "${w[i]##*/}" = agent-queue ] || continue
    verb="${w[i + 1]-}" slug="" flag=""
    case "$verb" in cancel | return | move) ;; *) continue ;; esac
    for ((j = i + 2; j < ${#w[@]}; j++)); do
      case "${w[j]}" in
        '&&' | '||' | '|' | ';') break ;;
        --drop) flag=drop ;;
        --status=cancelled) flag=cancelled ;;
        --status) [ "${w[j + 1]-}" != cancelled ] || flag=cancelled ;;
        -*) ;;
        *) [ -n "$slug" ] || slug="${w[j]}" ;;
      esac
    done
    [ -z "$slug" ] || printf '%s\t%s\t%s\n' "$verb" "$slug" "$flag"
  done
}

# human-work <ask id> -- each active item the human asked for (human_work) that the ask, once answered,
# could take off the queue past cancel_guard, one slug per line: one its resume command cancels (cancel,
# move --status cancelled), returns with --drop or returns with no board row (the chain a return takes
# included), and one the ask names while it offers a cancel or drop option, the answer cancel_guard
# reads. agent-ask makes such an ask an approval and the judge holds an older one, since only the human
# drops their own work (ar-5962: the judge answered PVqj0D, whose resume cancelled hc-820, a row the
# human had requested). The tests are human_work's and cancel_guard's own, so the two cannot drift.
cmd_human_work() {
  local id="${1:-}" f verb slug flag g s FILES=()
  # gate: none
  [[ "$id" =~ ^[A-Za-z0-9_-]+$ ]] || die "usage: agent-queue human-work <ask id>"
  f="$(compgen -G "$AQ_ASKS/*/$id.md" | awk 'NR == 1')"
  [ -n "$f" ] || die "ask $id: no such ask"
  lock_read
  {
    while IFS=$'\t' read -r verb slug flag; do
      g="$(find_item "$slug")" || continue
      case "$verb:$flag" in
        cancel:* | move:cancelled) printf '%s\t%s\n' "$slug" "$g" ;;
        return:drop) chain_of "$slug" "$g" ;;
        return:*) chain_of "$slug" "$g" | while IFS=$'\t' read -r s g; do [ -n "$(item_row "$g")" ] || printf '%s\t%s\n' "$s" "$g"; done ;;
      esac
    done < <(resume_takes "$(sed -n '/^resume: */{s///p;q;}' "$f")") |
      while IFS=$'\t' read -r s g; do human_work "$(fm_get "$g" from)" "$(fm_get "$g" tags)" && printf '%s\n' "$s"; done
    ask_offers_cancel "$id" && list_files waiting review running queued
    if ((${#FILES[@]})); then
      # The header's slug, from and tags lines alone, in one pass, as ask-holds reads them. A tab is IFS
      # whitespace, so an empty from would hand the tags to read as from.
      awk -v OFS='\t' '
        function flush() { if (slug != "") print slug, (from == "" ? "-" : from), tags }
        FNR == 1 { flush(); slug = ""; from = ""; tags = ""; head = 1 }
        !head { next }
        $0 == "---" { head = 0; next }
        /^slug: / { slug = substr($0, 7) }
        /^from: / { from = substr($0, 7) }
        /^tags: / { tags = substr($0, 7) }
        END { flush() }' "${FILES[@]}" |
        while IFS=$'\t' read -r s g flag; do human_work "$g" "$flag" && ask_names "$f" "$s" && printf '%s\n' "$s"; done
    fi
  } | sort -u
  return 0
}

cmd_stats() {
  local json="" flow=false since
  since="$(since_day 7)"
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --flow) flow=true; shift ;;  # only day-log reads it, and the hub polls stats
      --since) since="$(since_day "${2:?}")" || exit 1; shift 2 ;;
      *) die "unknown option: $1" ;;
    esac
  done
  local stats
  # shellcheck disable=SC2086
  stats="$(snap_json . $ACTIVE done --since "$since" | jq -c --arg since "$since" --argjson flow "$flow" '
    def mins($a; $b): if $a and $b then ((($b | fromdateiso8601) - ($a | fromdateiso8601)) / 60 | floor) else empty end;
    def median: sort | if length == 0 then null else .[length / 2 | floor] end;
    def p90: sort | if length == 0 then null else .[(length * 0.9 | ceil) - 1] end;
    def age: ((now - (. | fromdateiso8601)) / 60 | floor);
    # Wait runs from ready (ITEM_JQ), so a deliberate hold is not read as dispatch latency. A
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
    def stage($name; f): [.[] | select((f // "") != "") | {day: (f | fromdateiso8601 | strflocaltime("%F")), stage: $name, item: .}];
    def at($name): map(select(.stage == $name) | .item);
    (map(select(.state == "done"))) as $done
    | (map(select(.state == "queued"))) as $queued
    # An item with no queued: stamp is named, never a bare "strptime/1 requires string inputs" (ar-1405).
    | ($queued | map(select(.hold == null) | {slug, project, minutes: (if (.queued | type) == "string" then .queued | age
        else error("queued item \(.slug // .file) has no queued: stamp") end)}) | sort_by(-.minutes)) as $runnable
    | {since: $since,
       active: (map(select(.state != "done")) | count_by(.state)),
       done: ($done | count_by(.status // "unknown")),
       wait_minutes_median: (waited | median),
       wait_minutes_p90: (waited | p90),
       started_at_once: (waits | map(select(. == 0)) | length),
       chain: {by_priority: (handoffs | by_priority),
         h24: (handoffs | map(select((.at | fromdateiso8601) >= now - 86400)) | by_priority)},
       sitting: {queued: ($queued | length), runnable: ($runnable | length),
         held: ($queued | map(select(.hold)) | length),
         held_by: ($queued | map(select(.hold)) | count_by(.hold | hold_kind)),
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
       # Per local day, the day day-log keeps: each item counts on the day it reached that stage.
       # .waiting is the last move to waiting, so an item that waited twice counts on the later day.
       flow: (if $flow | not then null else (stage("queued"; .queued) + stage("started"; .started) + stage("waiting"; .waiting)
           + stage("review"; .review) + ($done | stage("done"; .finished)))
         | map(select(.day >= $since)) | group_by(.day)
         | map(at("done") as $fin | at("started") as $went | {key: .[0].day, value: {
             queued: (at("queued") | length), started: ($went | length), waiting: (at("waiting") | length),
             review: (at("review") | length), done: ($fin | length), ok: ($fin | map(select(.status == "ok")) | length),
             failed: ($fin | map(select(.status == "failed")) | length),
             cancelled: ($fin | map(select(.status == "cancelled")) | length),
             lead_minutes: ([$fin[] | mins(.queued; .finished)] | spread),
             wait_minutes: ($went | waited | spread),
             run_minutes: ([$fin[] | mins(.started; .finished)] | spread)}})
         | from_entries end),
       by_project: ($done | group(.project)),
       by_source: ($done | group(source)),
       by_end: ($done | map(select((.end_reason // "") != "")) | count_by(.end_reason)),
       done_by_tag: ([$done[] | (.tags // "" | split(" ") | map(select(. != ""))[]) as $t | {t: $t}] | count_by(.t))}')" || exit 1
  if [ -n "$json" ]; then printf '%s\n' "$stats"; return 0; fi
  jq -r 'def dur: if . == null then "-" elif . >= 120 then "\(. / 60 | floor)h" else "\(.)m" end;
    def pairs: to_entries | map("\(.key) \(.value)") | join(", ");
    def chain_line: if . == {} then "none" else to_entries | sort_by(.key | {urgent: 0, high: 1, normal: 2, low: 3}[.] // 4)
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
