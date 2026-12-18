# shellcheck shell=bash
# agent-queue lib/list.sh: The read-only listings (list, next, show, mine, mix, ask-holds, human-work, stats, admission and lock-miss) and the index and JSON views they read (queue_index, items_json, item_json, snap_json, collect). The store core (lock, find, states, moves) is Rust, called through lib/core.sh.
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

cmd_list() {
  local json="" state=active date="" since="" points="" brief="" keys=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --points) points=1; shift ;;
      --cached) local -x AQ_PR_STALE_OK=1; shift ;;   # a stale open-PR list answers, refreshed behind the read (glue.sh pr_list_refresh_bg)
      --brief) brief=--brief; shift ;;
      --keys) keys="${2:?}"; keys="${keys//,/ }"; shift 2 ;;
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
  # shellcheck disable=SC2206 # states is a word list
  local sel=($states ${date:+--date "$date"} ${since:+--since "$since"}) items
  [ -n "$points" ] || [ -n "$json" ] || points=1
  [ -z "$brief$keys" ] || { [ -n "$json" ] && [ -z "$points" ]; } || die "--brief and --keys are for --json alone: --points reads the sizes, which need no body cut either way"
  # A queue that cannot be read is a failure, never an empty list: a reader that acts on what is
  # missing (plans_orphaned) would read every item as gone. --json alone prints from the listing's own
  # jq, one item a line: a second jq over a 6-day listing's 7 MB cost 0.2 s (ar-7706).
  if [ -z "$points" ]; then
    if [ -n "$keys" ]; then
      snap_json --heads "$keys" ".[]" "${sel[@]}" || die "could not read the queue"
    else
      snap_json $brief "$(order_filter "${sel[@]}") | .[]" "${sel[@]}" || die "could not read the queue"
    fi
    return 0
  fi
  # The order's board read (row_prios) covers every row a live item works, so with no done item listed
  # the sizes join from that read instead of a second one: 0.12 s of a queued listing on hp-victus (ar-9524).
  local AQ_ROW_FEED=""
  [[ " $states " == *" done "* ]] || AQ_ROW_FEED="$(scratch_mktemp)" || die "could not make a temp file"
  local crc=0
  items="$(collect "${sel[@]}")" || crc=$?
  [ "$crc" -ne 0 ] || items="$(sizing_join "$items")"
  [ -z "$AQ_ROW_FEED" ] || rm -f -- "$AQ_ROW_FEED"
  [ "$crc" -eq 0 ] || die "could not read the queue"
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

# show <slug> [--json [--points]] [--sid <id>]: the item's active copy, else its latest done one.
# --sid <id> asks for the copy a session works (the Stop hooks 91-item-open and 94-self-close): one that does
# not name <id> on sessions: also reads origin, then the latest done copy that names <id>; when none names it and <id> is the run fleet-dispatch
# started for this item ($AGENT_QUEUE_SID with $AGENT_QUEUE_ITEM), it exits 3 (SHOW_UNSEEN): dispatch claims
# that id as it starts the run, so a copy without it is an older run's, and this run's start has reached
# neither this clone nor origin yet. It still prints that older copy, if any, for the keys an item keeps
# across runs (from:, tags:; 91-item-open's auto:train exemption).
cmd_show() {
  local slug="${1:?usage: agent-queue show <slug>}" f json='' points='' sid=''
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --points) points=1; shift ;;
      --sid) sid="${2:?--sid needs a value}"; shift 2 ;;
      *) die "usage: agent-queue show <slug> [--json [--points]] [--sid <id>]" ;;
    esac
  done
  # An active plan item reads phases: where its lines sit now: that write takes the lock, then the read shares it.
  if [ -d "$AQ_DIR" ] && f="$(find_item "$slug")" && [ -n "$f" ] && [ -n "$(fm_get "$f" phase_keys)" ]; then
    [ -n "${AQ_LOCKED-}" ] || lock
    f="$(find_item "$slug")" || f=''
    [ -z "$f" ] || phases_resolve "$f"
    [ -n "${AQ_LOCKED-}" ] || unlock
  fi
  lock_read
  f="$(find_item "$slug" any)"
  # An item this clone lacks may be on origin: a worker's session asks for the item a dispatcher on another
  # host started there before this clone pulled it, and read 'no item' and added a second copy (pmp-427,
  # 2026-12-06, ar-8035). A copy that does not name the --sid session is the same case for a run whose item
  # this clone held from an earlier run: the workstation read ar-9019's first, done run while the dispatcher
  # had started a second (2026-12-11, ar-9389). A hit never reads origin; a miss costs one fetch, and a sync
  # only when origin changed that slug, when the local answer was stale. Still unnamed, an older done copy
  # that names the session answers: its run landed and the item was promoted again (ar-9893, ar-10353).
  if [ -z "$f" ] || { [ -n "$sid" ] && ! names_sid "$f" "$sid"; }; then
    unlock_read
    fresh_item "$slug"
    lock_read
    f="$(find_item "$slug" any "$sid")"
  fi
  local rc=0
  if [ -n "$sid" ] && [ "$sid" = "${AGENT_QUEUE_SID:-}" ] && [ "$slug" = "${AGENT_QUEUE_ITEM:-}" ] &&
    { [ -z "$f" ] || ! names_sid "$f" "$sid"; }; then
    echo "agent-queue: $slug: no copy here or on origin names $sid, the run fleet-dispatch started for it; its start has not reached this clone" >&2
    [ -n "$f" ] || exit "$SHOW_UNSEEN"
    rc=$SHOW_UNSEEN
  fi
  [ -n "$f" ] || die "no item: $slug"
  show_print "$f" "$json" "$points" || return
  return "$rc"
}

# show_print <file> <json> <points>: cmd_show's output for one item file.
show_print() {
  local f="$1" json="$2" points="$3" show_j
  if [ -n "$json" ] && [ -n "$points" ]; then
    item_json "$f" show_j || return
    sizing_join "[$show_j]" | jq -c '.[0]'; return 0
  fi
  if [ -n "$json" ]; then item_json "$f"; return; fi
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
# (the add), and agent-ask's guards (no closer cancels it, an answer starts a dispatch pass) read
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

# answer_spares <ask id> <answer>: the answer drops nothing as cancel_guard reads one: its first word, cut as
# cancel_guard cuts it, is one of the ask's options and not cancel or drop, and no word of it says cancel or
# drop (AQ_CANCEL_WORD). Any other answer is held for the human: cancel_guard also takes a worded one
# through agent-ask answer-names ("dropping it", an option's note), which a word match alone would miss.
answer_spares() {
  local a opts
  read -r a _ <<<"$2"; a="${a%[.,;:!]}"; a="${a,,}"
  [ -n "$a" ] && ! grep -qxE "$AQ_CANCEL_ANSWERS" <<<"$a" && ! grep -qiE "$AQ_CANCEL_WORD" <<<"$2" || return 1
  opts="$(ask_options "$1" | sed 's/[=[:space:]].*//; s/[.,;:!]$//' | tr '[:upper:]' '[:lower:]')"
  grep -qxF -- "$a" <<<"$opts"
}

# human-work <ask id> [--answer <answer>] -- each active item the human asked for (human_work) that the ask,
# once answered, could take off the queue past cancel_guard, one slug per line: one its resume command cancels
# (cancel, move --status cancelled), returns with --drop or returns with no board row (the chain a return takes
# included), and one the ask names while it offers a cancel or drop option, the answer cancel_guard reads.
# With --answer, the named ones count unless that answer drops nothing (answer_spares): keep, park or
# return takes nothing off the queue, so agent-ask lets the judge give it. The resume's count on any
# answer. Only the human drops their own work (ar-5962: the judge answered PVqj0D, whose resume cancelled
# hc-820, a row the human had requested). The tests are human_work's and cancel_guard's own, so the two
# cannot drift.
cmd_human_work() {
  local id="${1:-}" f verb slug flag g s named=1 FILES=()
  # gate: none
  [[ "$id" =~ ^[A-Za-z0-9_-]+$ ]] || die "usage: agent-queue human-work <ask id> [--answer <answer>]"
  f="$(compgen -G "$AQ_ASKS/*/$id.md" | awk 'NR == 1')"
  [ -n "$f" ] || die "ask $id: no such ask"
  if [ "${2:-}" = --answer ] && answer_spares "$id" "${3:-}"; then named=""; fi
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
    [ -n "$named" ] && ask_offers_cancel "$id" && list_files waiting review running queued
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

# lock-miss [--hours H] [--max N] -> one line: the lock timeouts in the miss log in the last H hours
# (1) against the bound N (3), with the latest one's command and caller, and the pid and command
# holding .lock when the kernel named one (ar-5560); exit 1 when over the bound, 2 when the log cannot
# be read. The report and its defaults are the store core's (queue/miss.rs, queue/cli.rs).
cmd_lock_miss() { aq_store lock-miss --log "$AQ_LOCK_MISS_LOG" "$@"; }

# header_rows < "<mtime>\t<file>" lines -> one line per file, fields split by \x1f: the file, its
# mtime, then the first slug, finished, status, after, tags, project, mode, phases, weight and
# priority of its header (HDR_AWK).
header_rows() {
  LC_ALL=C awk -F '\t' "$HDR_AWK"'{
    f = $2; delete h
    while ((getline line < f) > 0 && line != "---") if (hdr(line) && !(HK in h)) h[HK] = HV
    close(f)
    hdr_row(f, $1) }'
}

# queue_index active | done <slug>... -> header_rows for every item file in the active states, or in
# done/ for the files of these slugs. A done file is named <yyyymmdd-hhmmss>-<slug>.md, or
# <slug>-<n>.md when the slug finished twice that day (move_to), so one find lists done/ and one awk keeps
# the names of the wanted slugs, read from the name: a -name pattern per slug matched every name against
# every slug, and the index then read all 12k headers (ar-7521). The header's slug still decides
# (index_rows keys by it). done with no slug reads nothing.
queue_index() {
  local d=() s
  if [ "$1" = done ]; then
    shift
    [ $# -gt 0 ] && [ -d "$AQ_DIR/done" ] || return 0
    find "$AQ_DIR/done" -mindepth 2 -maxdepth 2 -name '*.md' ! -name '.*' ! -path "$AQ_DIR/done/.*" -printf '%T@\t%p\n' |
      LC_ALL=C awk -F '\t' 'NR == FNR { k[$0] = 1; next }
        { n = split($2, P, "/"); b = P[n]; sub(/\.md$/, "", b); sub(/^[0-9]+-[0-9]+-/, "", b); s = b; sub(/-[0-9]+$/, "", s)
          if ((b in k) || (s in k)) print }' <(printf '%s\n' "$@") -
  else
    for s in $ACTIVE; do [ -d "$AQ_DIR/$s" ] && d+=("$AQ_DIR/$s"); done
    [ "${#d[@]}" -eq 0 ] || find "${d[@]}" -maxdepth 1 -name '*.md' ! -name '.*' -printf '%T@\t%p\n'
  fi | header_rows
}

# index_load -> fills the caller's index (items_json declares it) from queue_index: by file QI_AFTER, QI_TAGS and, for an item with no weight line, QI_WMETA
# (project, mode and phases). It reads the active states only, so it runs under the shared lock. What
# of done/ the listing needs it records, for done_side to read once the lock is let go: QI_DONE_WANT,
# the slugs the listed active items wait on. done/ holds most of the queue (12k files), so reading it
# under the lock held every writer off for seconds while hub, agent-web and dispatch listed it (ar-5532).
index_load() { # <listed file>...
  local f s
  local -A want=()
  index_rows "$(queue_index active)"
  for f in "$@"; do
    case "$f" in "$AQ_DIR"/done/*) continue ;; esac
    for s in ${QI_AFTER[$f]-}; do want[$s]=1; done
  done
  QI_DONE_WANT=("${!want[@]}")
}

# done_side <header_rows lines of the listed done files (item_recs AQ_RECS_TO)> -> the side table entries (item_side) of those files,
# and QI_FIN for QI_DONE_WANT: each waited-on slug's latest done finish, the item
# latest_done picks (finished, then mtime, then path), over the slugs index_load recorded and those the
# listed done files wait on. The listed files' headers come from their records, so done/ is read once;
# a listed file's own line carries mtime 0, its line from the slug read the real one. Only those slugs:
# the index read every done header when a listing held one done item, about 2.5 s at load 13 (ar-7521).
# One awk does what a shell loop per done file did, 0.9 s over a week's 3.6k items (ar-7868): a done
# item's side entry is its `after:` items' latest finish alone (a hold is a queued item's), and only one
# with no weight line goes through item_side, for weight_of. A done file that moves on meanwhile (reopen)
# is read as an older one or as none, as a listing's own read of it is.
done_side() {
  local listed="$1" out f a p mo ph afin
  # shellcheck disable=SC2046 # slugs hold no space
  out="$({ printf '%s\n' "${QI_DONE_WANT[@]}" "$listed"; printf '\035\n'
    queue_index done "${QI_DONE_WANT[@]}" $(cut -d $'\x1f' -f 6 <<<"$listed"); } |
    LC_ALL=C awk -F '\037' -v nw="${#QI_DONE_WANT[@]}" '
      NR <= nw { want[$0] = 1; next }
      $0 == "\035" { q = 1; next }
      $1 == "" { next }
      !q { n++; lf[n] = $1; la[n] = $6; lw[n] = $11; lm[n] = $8 "\037" $9 "\037" $10 }
      $3 != "" { key = $4 "\t" $2 "\t" $1; if (!(key < latest[$3])) { latest[$3] = key; st[$3] = $5; fin[$3] = $4 } }
      END {
        for (s in want) if (s in latest) printf "S\037%s\037%s\037%s\n", s, st[s], fin[s]
        for (i = 1; i <= n; i++) {
          if (la[i] == "" && lw[i] != "") continue
          afin = ""; k = split(la[i], a, " ")
          for (j = 1; j <= k; j++) if (!(fin[a[j]] < afin)) afin = fin[a[j]]
          if (lw[i] == "") printf "W\037%s\037%s\037%s\n", lf[i], lm[i], afin
          else if (afin != "") printf "E\037%s\037%s\n", lf[i], afin
        }
      }')"
  while IFS=$'\x1f' read -r f a p mo ph afin; do
    case "$f" in
      S) QI_FIN[$a]="$mo" ;;
      W) item_side "$a" "" "" "" "$p" "$mo" "$ph" "$afin" ;;
      E) printf '%s\x1f\x1f\x1f%s\x1f\x1e' "$a" "$p" ;;
    esac
  done <<<"$out"
}

index_rows() { # <queue_index active output>
  local f after tags project mode phases w
  while IFS=$'\x1f' read -r f _ _ _ _ after tags project mode phases w _; do
    [ -n "$f" ] || continue
    [ -z "$after" ] || QI_AFTER[$f]="$after"
    [ -z "$tags" ] || QI_TAGS[$f]="$tags"
    [ -n "$w" ] || QI_WMETA[$f]="$project"$'\x1f'"$mode"$'\x1f'"$phases"
  done <<<"$1"
}

# item_recs <file>... -> one record per item file for ITEM_JQ, all read by one awk: state, file,
# task (its comment block cut, COMMENTS_AWK), the first weight in its header and the comment lines, then its header keys and values; fields end in \x1f and
# the record in \x1e. Header keys by HDR_AWK; the object keeps the last of a repeated key and the
# rules (after, tags, weight) read the first. A file gone by the time it is read (moved or finished
# after the listing) is no item: read as one, it kept its listed state and lost every header, and
# stats crashed on its missing queued: (ar-1405).
# AQ_BRIEF=1: the task is cut to its first line, the lines that name a plan phase (CHAIN_JQ's chain_high, which orders a listing)
# and the last `## Blocked`/`## Unblocked` heading (the line ITEM_JQ's hold reads), so a record is the header keys and the
# comments, never the body, and the listing's order and hold are the full one's (items_json --brief).
# AQ_KEYS=<key...>: the header alone, task empty, and only those keys in the record (items_json --heads); the
# weight field still reads the first weight.
# AQ_RECS_TO=<file>: the records are appended to that file, and each file's header_rows line (mtime 0) goes to
# stdout instead, so a listing reads a done header once (done_side) and never holds a week's 8 MB of records in
# a shell variable: each copy of it cost the shell about 0.07 s (ar-7868).
# It runs in the C locale, as header_rows and queue_index do: they split on ASCII bytes, which no UTF-8
# character holds, so the answer is the same at half the CPU of a UTF-8 locale (ar-7868).
item_recs() {
  printf '%s\n' "$@" | LC_ALL=C AQ_KEYS="${AQ_KEYS-}" AQ_BRIEF="${AQ_BRIEF-}" AQ_RECS_TO="${AQ_RECS_TO-}" AQ_DONE="$AQ_DIR/done/" AQ_HEADERLESS_LOG="$AQ_HEADERLESS_LOG" AQ_NOW="$(now_utc)" awk "$HDR_AWK$SKIP_AWK$COMMENTS_AWK"'
  function brief(t,  L, n, i, last, out) {
    n = split(t, L, "\n"); last = ""; out = L[1]
    for (i = 2; i <= n; i++) {
      if (L[i] ~ /(^|[ \t])Phases? [0-9]+( and [0-9]+)* of the plan \/[^:]+\.md:/) out = out "\n" L[i]
      if (L[i] ~ /^## ([Uu]n)?[Bb]locked($|[^A-Za-z0-9_])/) last = L[i]
    }
    return last == "" ? out : out "\n" last
  }
  BEGIN { to = ENVIRON["AQ_RECS_TO"]; bf = ENVIRON["AQ_BRIEF"] != ""; nk = split(ENVIRON["AQ_KEYS"], ks, " "); for (i = 1; i <= nk; i++) keep[ks[i]] = 1 }
  {
    f = $0; task = ""; body = 0; w = ""; sw = 0; kv = ""; hs = 0; got = 0
    if (to != "") delete h
    while ((r = (getline line < f)) > 0) {
      got = 1
      if (body) { task = task line "\n"; continue }
      if (line == "---") { if (nk) break; body = 1; continue }
      if (hdr(line)) {
        if (!nk || HK in keep) kv = kv HK "\037" HV "\037"
        if (HK == "weight" && !sw++) w = HV; if (HK == "slug" && HV != "") hs = 1
        if (to != "" && !(HK in h)) h[HK] = HV
      }
    }
    close(f)
    if (r < 0 && !got) next
    if (index(f, ENVIRON["AQ_DONE"]) == 1) st = "done"; else { st = f; sub(/\/[^\/]*$/, "", st); sub(/.*\//, "", st) }
    if (!hs && st != "done") { skip_headerless(f); next }
    sub(/\n+$/, "", task)
    cm_split(task); task = bf ? brief(CM_TASK) : CM_TASK
    if (to == "") { printf "%s\037%s\037%s\037%s\037%s\037%s\036", st, f, task, w, CM, kv; next }
    printf "%s\037%s\037%s\037%s\037%s\037%s\036", st, f, task, w, CM, kv >> to
    hdr_row(f, 0) }'
}

# item_side <file> <after> <tags> <weight> <project> <mode> <phases> <after's finish> -> the file's
# entry in ITEM_JQ's side table, from its header values: the hold of a queued item (HB_WHY and HB_STACK,
# which the caller filled for every queued file it lists with one holds_load), a weight for an item with no
# weight line, and the finish of its `after:` item; nothing when all three are empty.
item_side() {
  local HOLD="${HB_WHY[$1]-}" WEIGHT="" HOLD_STACK="${HB_STACK[$1]-}"
  [ -n "$4" ] || weight_of "$5" "$6" "$7"
  [ -z "$HOLD$WEIGHT$8$HOLD_STACK" ] || printf '%s\x1f%s\x1f%s\x1f%s\x1f%s\x1e' "$1" "$HOLD" "$WEIGHT" "$8" "$HOLD_STACK"
}

# heads_need <keys> -> the header keys that deriving `by` and `row` read (origin; row, from) and the keys omit, one line.
heads_need() {
  local want=" $1 " k
  [[ "$want" != *" by "* ]] || [[ "$want" == *" origin "* ]] || printf ' origin'
  [[ "$want" != *" row "* ]] || for k in row from; do [[ "$want" == *" $k "* ]] || printf ' %s' "$k"; done
}

# heads_build <keys> -> the --heads program (REC_JQ, DERIVE_JQ, heads_derive, HEADS_BODY): `by` and `row` named in the keys are derived
# as ITEM_JQ derives them (DERIVE_JQ), and the header keys they read (heads_need) are dropped again.
heads_build() {
  local want=" $1 " d="." drop="" k
  [[ "$want" != *" by "* ]] || d+=" | derive_by"
  [[ "$want" != *" row "* ]] || d+=" | derive_row"
  for k in $(heads_need "$1"); do drop+=" | del(.$k)"; done
  printf '%s%sdef heads_derive: %s%s; %s' "$REC_JQ" "$DERIVE_JQ" "$d" "$drop" "$HEADS_BODY"
}

# items_json [--brief] [--rows | --heads] <jq filter> <file>... -> these items as one JSON array (ITEM_JQ) through the filter.
# --brief cuts each task to its first line, its plan-phase lines and its last Blocked heading (item_recs AQ_BRIEF) and derives everything
# else as a full listing does: the order and the hold a body sets still read, so a reader of header keys, hold, ready and the title line gets the same values from
# a fraction of the records. ITEM_JQ slurped a week of done bodies, 52-170M a scorecard read (ar-9435).
# --rows derives no hold or weight (no index_load, no item_side), so its ready is not a wait: an item
# carries its header keys, state, file and task alone, for a writer that reads only those (collect_rows).
# --heads <keys> reads the header alone and keeps only those keys (item_recs AQ_KEYS): an item is its keys,
# state and file, and no ITEM_JQ field is derived but `by` and `row` when named (heads_build), for a count over header keys alone
# (class_started) or a month of done items (list --keys). ITEM_JQ
# over a week of done headers cost 0.28 s a listing for fields the count never reads (ar-7521, ar-7868).
# A listing reads every active header once (index_load) and the listed files once (item_recs), and asks every
# queued item's hold in one call (holds_load), never a fork per file or per `after:` slug. The shared lock covers the active states
# alone: the done index and the listed done files are read after it is let go (ar-5532).
items_json() {
  local rows="" keys="" build="$ITEM_JQ" filter f a w p mo ph s afin brief=""
  [ "$1" != --brief ] || { brief=1; shift; }
  case "$1" in
    --rows) rows=1; shift ;;
    --heads) rows=1 keys="${2:?}"; shift 2 ;;
  esac
  [ -z "$keys" ] || { build=$(heads_build "$keys"); keys="$keys$(heads_need "$keys")"; }
  filter="$1"
  shift
  [ $# -gt 0 ] || { unlock_read; jq -nc "[] | $filter"; return; }
  local -A LIST_MEMO=() QI_FIN=() QI_AFTER=() QI_TAGS=() QI_WMETA=() HB_WHY=() HB_DEAD=() HB_STACK=()
  local LIST_MEMO_ON=1 recs listed="" act=() old=() held=() rc hfd hpid="" hout
  local -a QI_DONE_WANT=()
  for f in "$@"; do
    case "$f" in "$AQ_DIR"/done/*) old+=("$f") ;; *) act+=("$f") ;; esac
  done
  recs="$(scratch_mktemp)" || { unlock_read; return 1; }
  [ -n "$rows" ] || index_load "$@"
  [ ${#act[@]} -eq 0 ] || AQ_BRIEF=$brief AQ_KEYS=$keys AQ_RECS_TO="$recs" item_recs "${act[@]}" >/dev/null
  unlock_read
  # Only done_side reads the done files' header lines, and --rows and --heads run no done_side.
  if [ ${#old[@]} -eq 0 ]; then :; elif [ -n "$rows" ]; then AQ_BRIEF=$brief AQ_KEYS=$keys AQ_RECS_TO="$recs" item_recs "${old[@]}" >/dev/null
  else listed="$(AQ_BRIEF=$brief AQ_KEYS=$keys AQ_RECS_TO="$recs" item_recs "${old[@]}")"; fi
  {
    # done_side first: it sets QI_FIN, which the active items' finishes read. The holds' call (holds_load's)
    # runs while it reads done/, its answer read after: each was about 0.1 s of a queued listing on hp-victus,
    # one after the other (ar-9524).
    [ -n "$rows" ] || {
      for f in "${act[@]}"; do [[ "$f" != */queued/* ]] || held+=("$f"); done
      if [ ${#held[@]} -gt 0 ]; then
        exec {hfd}< <(for f in "${held[@]}"; do
          printf '%s\x1f%s\x1f%s\x1f\n' "${QI_AFTER[$f]-}" "${QI_TAGS[$f]-}" "$f"; done | hold_store hold-for)
        hpid=$!
      fi
      done_side "$listed"
      if [ -n "$hpid" ]; then
        hout="$(cat <&"$hfd")"
        exec {hfd}<&-
        if wait "$hpid"; then holds_apply "$hout" "${held[@]}"; fi
      fi
      for f in "${act[@]}"; do
        a="${QI_AFTER[$f]-}" w=1 p="" mo="" ph="" afin=""
        for s in $a; do [[ "${QI_FIN[$s]-}" < "$afin" ]] || afin="${QI_FIN[$s]-}"; done
        [ -z "${QI_WMETA[$f]+x}" ] || { w=""; IFS=$'\x1f' read -r p mo ph <<<"${QI_WMETA[$f]}"; }
        item_side "$f" "$a" "${QI_TAGS[$f]-}" "$w" "$p" "$mo" "$ph" "$afin"
      done
    }
    printf '\x1d'
    cat -- "$recs"
  } | jq -Rsc "$build | $filter"
  rc=$?
  rm -f -- "$recs"
  return "$rc"
}

# item_json <file> [<var>] -> that item as one JSON object, on stdout or, given a var, into it. One item
# asks the store for its own `after:` items instead of reading the whole queue's index, once the lock is let
# go, as a listing reads done/. A caller under the shared lock that wants the object in a variable passes
# the var: in a $(...) the unlock is the subshell's, and the caller held the lock through every hold the
# item derives and whatever it did with the answer (show --points held it through notes board, ar-5532).
item_json() {
  local f m slug fin st a tags project mode phases w d s fs afin="" recs out
  local -A HB_WHY=() HB_DEAD=() HB_STACK=()
  IFS=$'\x1f' read -r f m slug fin st a tags project mode phases w _ < <(printf '0\t%s\n' "$1" | header_rows)
  recs="$(item_recs "$1")"
  unlock_read
  [ -n "$recs" ] || return 1 # no slug header: item_recs named it on stderr, and an empty answer is not an item
  for s in $a; do
    d="$(latest_done "$s")"; [ -n "$d" ] || continue
    fs="$(fm_get "$d" finished)"; [[ "$fs" < "$afin" ]] || afin="$fs"
  done
  [[ "$1" != */queued/* ]] || holds_load "$1" < <(printf '%s\x1f%s\x1f%s\x1f\n' "$a" "$tags" "$1")
  out="$({ item_side "$1" "$a" "$tags" "$w" "$project" "$mode" "$phases" "$afin"; printf '\x1d%s' "$recs"; } |
    jq -Rsc "$ITEM_JQ | .[]")" || return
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
# window_days or are still running, waiting or in review (the mix's count, so a class that just started one
# is not picked again as if it had not). It reads without the lock: an item moves between states by a rename
# and a write rewrites it by one, so a race miscounts one item at worst, and a second lock wait per listing
# would double every list's wait under load (a held lock made each 10 s on 2026-11-18).
class_started() {
  local cfg=$1 FILES=()
  list_files done --since "$(window_day "$cfg")" running waiting review
  items_json --heads "$CLASS_KEYS $STARTED_KEYS" "$CLASS_JQ $STARTED_JQ $cfg"' as $cfg | started_counts($cfg)' "${FILES[@]}"
}

# window_day <cfg> -> the first day of the mix window: window_days back, today counting as one.
window_day() { since_day "$(($(jq -r '.window_days // 7' <<<"$1") - 1))"; }

# mix_json [<states...> [--date D] [--since D]] -> a jq expression for the class config plus `done` and
# `live`, class_started's window and live counts (MIX_JQ's base); null when AQ_CLASSES is not `on` or
# class_cfg refuses it. Given the listing's own states and days, a listing that holds the whole window
# (running, waiting, review and done since its first day) counts its own rows, read once: the expression
# then reads the listed array, kept to the window. Reading done/ a second time cost a hub listing
# 0.7 s of its 5 (ar-7706).
mix_json() {
  local cfg w since="" st=" "
  cfg="$(class_cfg)" || { echo null; return 0; }
  while [ $# -gt 0 ]; do
    case "$1" in --since) since="$2"; shift 2 ;; --date) shift 2 ;; *) st+="$1 "; shift ;; esac
  done
  if [ -n "$since" ] && [[ "$st" == *" running "* && "$st" == *" waiting "* && "$st" == *" review "* && "$st" == *" done "* ]] &&
    w="$(window_day "$cfg")" && [[ ! "$since" > "$w" ]]; then
    printf '(%s as $cfg | [.[] | select(.state == "running" or .state == "waiting" or .state == "review"
      or (.state == "done" and (.file | split("/") | .[-2]) >= "%s"))] | started_counts($cfg) | $cfg + {done: .window, live: .live})' "$cfg" "$w"
    return 0
  fi
  class_window "$cfg" 2>/dev/null || echo null
}

# class_window <cfg> -> mix_json's base: the config plus `done` and `live`, class_started's window and live counts,
# each done day of the window read from its count file in AQ_MIX_CACHE while that file's key holds: AQ_DIR, the
# day, its directory's mtime (ns) and file count, and the config. Every item write is a rename, so a day's
# directory changes whenever its items do. A day whose key changed, and running, waiting and review, are read
# live, in one read. Window counts are sums over items, so the days' counts plus the live read's give
# class_started's answer; its `recent` reads the clock, so `mix` reads every item live. A day changed in the last
# second is counted and not kept: a write later in the same timestamp tick would leave its key as it was (git's
# racy-clean rule). The read was 0.4 s of a 1.3 s queued listing on hp-victus, 3.5k done headers (ar-9164).
# An empty AGENT_QUEUE_MIX_CACHE reads every day live.
class_window() {
  local FILES fs cfg=$1 since d m k n c v key now out line dir="" tmp keep="" kept=""
  local -A keys=()
  FILES=()
  since="$(window_day "$cfg")" || return
  [ -z "$AQ_MIX_CACHE" ] || dir="$AQ_MIX_CACHE/${AQ_DIR//\//_}"
  printf -v now '%(%s)T' -1
  while IFS=$'\t' read -r d m; do
    [[ ! "$d" < "$since" ]] || continue
    fs=("$AQ_DIR/done/$d"/*.md)
    [ -e "${fs[0]-}" ] || fs=()
    key="$AQ_DIR"$'\t'"$d $m ${#fs[@]}"
    if [ -n "$dir" ] && [[ "$d" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]]; then
      if { IFS= read -r k && IFS= read -r c && IFS= read -r v; } 2>/dev/null <"$dir/$d" && [ "$k" = "$key" ] && [ "$c" = "$cfg" ] &&
        [[ "$v" =~ ^\{(\"[^\"]+\":[0-9]+(,\"[^\"]+\":[0-9]+)*)?\}$ ]]; then
        kept+="${kept:+,}$v"
        continue
      fi
      [ "${m%.*}" -ge $((now - 1)) ] 2>/dev/null || { keys[$d]=$key; keep+="${keep:+,}\"$d\""; }
    fi
    FILES+=("${fs[@]}")
  done < <(find "$AQ_DIR/done" -mindepth 1 -maxdepth 1 -type d ! -name '.*' -printf '%f\t%T@\n' 2>/dev/null)
  list_files running waiting review
  # The first line is the answer; each day to keep follows as [<day>, <its window counts>].
  out="$(items_json --heads "$CLASS_KEYS $STARTED_KEYS" "$CLASS_JQ $STARTED_JQ $cfg as \$cfg | [$kept] as \$kept | [$keep] as \$keep
    | started_counts(\$cfg) as \$all
    | (map(select(.state == \"done\")) | group_by(.file | split(\"/\") | .[-2])
      | map({key: (.[0].file | split(\"/\") | .[-2]), value: started_counts(\$cfg).window}) | from_entries) as \$days
    | (\$cfg + {done: (reduce (\$kept[], \$all.window | to_entries[]) as \$e ({}; .[\$e.key] += \$e.value) | to_entries | sort_by(.key) | from_entries),
        live: \$all.live}),
      (\$keep[] | [., (\$days[.] // {})])" "${FILES[@]}")" || return
  printf '%s\n' "${out%%$'\n'*}"
  [ -n "$dir" ] || return 0
  # A day that left the window is never read again, nor a temp file of one (a listing killed mid-write).
  for k in "$dir"/* "$dir"/.2*; do n=${k##*/}; [ -e "$k" ] && [[ "${n#.}" < "$since" ]] && rm -f -- "$k"; done
  [ -n "$keep" ] && mkdir -p "$dir" 2>/dev/null || return 0
  while IFS= read -r line; do
    [[ "$line" =~ ^\[\"([0-9-]{10})\",(.*)\]$ ]] || continue
    d=${BASH_REMATCH[1]} v=${BASH_REMATCH[2]}
    # Written whole, then renamed in, so a concurrent listing never reads half a file.
    tmp="$(mktemp "$dir/.$d.XXXXXX" 2>/dev/null)" || continue
    printf '%s\n%s\n%s\n' "${keys[$d]}" "$cfg" "$v" >"$tmp" && mv -f -- "$tmp" "$dir/$d" || rm -f -- "$tmp"
  done < <(tail -n +2 <<<"$out")
}

# order_filter <states...> -> ORDER with $rowprio (row_prios), $agestep and $agenow bound. A listing with
# queued items binds $mix (mix_json, given the listing's states and days); any other orders without it, so a
# read of running or done items pays no read of done/. $agenow is AQ_AGE_NOW, else the wall clock.
# The board read (row_prios) runs while mix_json counts: each took about 0.15 s of a queued listing on
# hp-victus, one after the other (ar-9524).
order_filter() {
  local mix=null rows agenow="$AQ_AGE_NOW" rfd
  exec {rfd}< <(row_prios "$@")
  [[ " $* " != *" queued "* ]] || mix="$(mix_json "$@")"
  rows="$(cat <&"$rfd")"
  exec {rfd}<&-
  [ -n "$agenow" ] || printf -v agenow '%(%s)T' -1
  printf '%s %s %s %s %s %s as $mix | %s as $rowprio | %s as $agestep | %s as $agenow | %s' \
    "$HUMAN_ASK_JQ" "$CHAIN_JQ" "$CLASS_JQ" "$STARTED_JQ" "$MIX_JQ" "${mix:-null}" "${rows:-null}" "$AQ_AGE_STEP" "$agenow" "$ORDER"
}

# list_files <states...> [--date D] [--since D] -> appends the caller's FILES with the item files in
# those states, each state oldest first; done is one day (--date, today by default) or every day
# from --since on, which wins.
list_files() {
  local states=() date="" since="" s d n f
  while [ $# -gt 0 ]; do
    case "$1" in --date) date="$2"; shift 2 ;; --since) since="$2"; shift 2 ;; *) states+=("$1"); shift ;; esac
  done
  for s in "${states[@]}"; do
    if [ "$s" = "done" ] && [ -n "$since" ]; then
      for d in "$AQ_DIR"/done/*/; do
        n="${d%/}"; n="${n##*/}"
        [ -d "$d" ] && [[ ! "$n" < "$since" ]] || continue
        for f in "$d"*.md; do [ -e "$f" ] && FILES+=("$f"); done
      done
    elif [ "$s" = "done" ]; then
      for f in "$AQ_DIR/done/${date:-$(date +%F)}"/*.md; do [ -e "$f" ] && FILES+=("$f"); done
    else
      while IFS= read -r f; do FILES+=("$f"); done < <(items_in "$AQ_DIR/$s")
    fi
  done
}

# snap_json [--brief] [--rows | --heads <keys>] <jq filter> <states...> [--date D] [--since D] -> items_json of those states. With no
# lock held it takes the shared one for the listing and the read alone (items_json lets it go), so it
# runs where it reads: a $(...) cannot let go of a lock its parent holds.
snap_json() {
  local rows="" brief="" heads="" filter FILES=()
  [ "$1" != --brief ] || { brief=--brief; shift; }
  [ "$1" != --rows ] || { rows=--rows; shift; }
  [ "$1" != --heads ] || { heads="$2"; shift 2; }
  filter="$1"
  shift
  [ -n "${AQ_HELD-}" ] || lock_read
  list_files "$@"
  if [ -n "$heads" ]; then items_json --heads "$heads" "$filter" "${FILES[@]}"; else items_json $brief $rows "$filter" "${FILES[@]}"; fi
}

# collect <states...> [--date D] [--since D] -> a JSON array of items, in queue order.
collect() { snap_json "$(order_filter "$@")" "$@"; }

# collect_rows <states...> -> collect for a writer that reads only an item's slug, row and plan
# under the exclusive lock (link_row, repoint_row, add_plan): no hold, weight, ready or order is
# derived, which asked gh, rbw and asks for every queued item, about 2.5 s on 611 items (ar-2544).
collect_rows() { snap_json --rows . "$@"; }

# board_ids <board>:<key>... -> `notes board --json --id` of those rows' keys, each asked once: every row
# with one of those ids wherever it sits (open in any version, closed, dropped, rolled into a version
# note), so a listing reads only the rows its items work. The whole feed with 60 days of closed rows was
# 18.6 MB and 2.1 s per list at load 13, read twice with the row priorities (ar-7521). Nothing, and no
# read, when no key is given.
board_ids() {
  local k ids=()
  local -A seen=()
  for k in "$@"; do
    k="${k##*:}"
    [ -n "$k" ] && [ -z "${seen[$k]+x}" ] || continue
    seen[$k]=1 ids+=(--id "$k")
  done
  [ "${#ids[@]}" -eq 0 ] || notes board --json "${ids[@]}"
}

# row_feed <board>:<key>... -> the board read cmd_list's order made (AQ_ROW_FEED, every row a live item
# works) when it made one, else board_ids of those keys.
row_feed() {
  if [ -s "${AQ_ROW_FEED-}" ]; then cat -- "$AQ_ROW_FEED"; else board_ids "$@"; fi
}

# sizing_join <items json array> -> the array with each item's `points` and `size` band read from the
# board row it works (item_row's "<board>:<key>"), the one size store: board_ids names both on every
# row, open or closed; an open copy of a row wins over a closed one. An item with no row, or whose row
# is gone, keeps the `size:` it was started with and has no points. A board that cannot be read joins
# nothing: the list is still the queue.
sizing_join() {
  local joined keys=()
  mapfile -t keys < <(jq -r '.[].row // empty' <<<"$1" 2>/dev/null)
  [ "${#keys[@]}" -gt 0 ] && command -v notes >/dev/null && joined="$(jq -c --slurpfile b <(row_feed "${keys[@]}" 2>/dev/null |
    jq -c '[.rows[]? | select(.project != null and .id != null) | {key: (.project + ":" + .id), value: {points, size}, open: (.state == "open" or .state == "doing")}]
      | sort_by(.open) | map(del(.open)) | from_entries' 2>/dev/null) '
    ($b[0] // {}) as $m
    | map(($m[.row // ""] // {}) as $r
      | (if $r.size then .size = $r.size else . end) + (if $r.points then {points: $r.points} else {} end))' <<<"$1" 2>/dev/null)" &&
    [ -n "$joined" ] && { printf '%s\n' "$joined"; return 0; }
  printf '%s\n' "$1"
}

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

# row_prios <states...> -> {"<board>:<id>": priority} of each open board row an item in those states
# (done aside) works (its row: or from: board: header, ITEM_JQ's .row), one board_ids read of those rows,
# or nothing when no item works a row or notes cannot answer (each item then keeps its own line). The
# row is where an item's priority lives (ar-3011): ORDER's row_prio reads it, so a retag re-ranks the
# item. Only the rows items work: the map is bound into the jq program text, and the whole board's
# (4,700 rows) was past the kernel's argument limit, so every ordered list failed. An untagged row reads
# normal in the feed, as fleet-dispatch row_priority maps it. With AQ_ROW_FEED set (cmd_list) the board
# read itself goes to that file too, for the listing's sizes (sizing_join).
row_prios() {
  aq_story row-prios --states "$*" ${AQ_ROW_FEED:+--feed "$AQ_ROW_FEED"} || store_rc $?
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

# weight_of <project> <mode> <phases> -> sets WEIGHT, heavy or light, for a listed item with no weight line
# (src/queue/addsteps.rs weight_of, which add_resolve's op asks too). The memo key holds only what the op
# reads (two phases or more, not which), so a listing asks once per project and mode.
weight_of() {
  local MEMO_V words
  read -ra words <<<"$3"
  memo "weight:$1:$2:$((${#words[@]} >= 2))" aq_store add-weight --map "$AQ_MAP" --project "$1" --mode "$2" --phases "$3"
  WEIGHT="$MEMO_V"
}
