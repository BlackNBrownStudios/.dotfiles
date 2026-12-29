# shellcheck shell=bash
# store-sync's pull feed, sourced by .local/bin/store-sync at start, whose helpers (g) and state
# (STORE_NAME, SYNC_BASE, SYNC_DIR) it uses.

# feed_pulled -- one chain-shaped line in $SYNC_DIR/pulled.jsonl for each queue item a pull brought into a new state
# (added, or moved to another state dir), and one per intake-ledger line a pull brought in (a peer's triage
# verdict on an agent row, or a dispatch, promote or land step, notes-cli intake_ledger.rs is_dispatch_step), so a
# reader on any machine sees what peers did to an item or an outbox line.
# The chain record (notes ingest.jsonl) is each machine's own, and only the lease holder imports the
# workers' lines (fleet-dispatch record), so a coordinator on another machine slept five hours through
# a close made on razer-laptop (2026-12-03, hc-1467, ar-7518). The feed is this store's local output,
# never the chain record, which the import and fleet-bench count. SYNC_BASE as in wake_on_pull, so a
# line is only what came in. The line's ts is the pull's, in the record's local form, so a reader's
# cursor compares it with this machine's clock only. Reader: coord-watch.
PULLED_KEEP=10000   # lines kept: about two days of moves and ledger lines (1000-1400 moves, 600 triage and 3400 dispatch-step ledger lines a day, 2026-12-17); trimmed once the feed is twice this
# This machine's chain record, which the lease holder's import fills with its workers' lines (not_held).
: "${PULLED_RECORD:=$HOME/.local/state/notes/ingest.jsonl}"
feed_pulled() {
  [ "$STORE_NAME" = agent ] && [ -n "${SYNC_BASE:-}" ] || return 0
  local feed="$SYNC_DIR/pulled.jsonl" head st path from to ts z host hdr line now act out=()
  local -A gone=()
  head=$(g rev-parse HEAD 2>/dev/null) && [ "$head" != "$SYNC_BASE" ] || return 0
  # strftime through printf, since BSD date (the mac-mini) has no %N or %:z; microseconds from
  # EPOCHREALTIME, so two pulls in one second still order after a reader's cursor.
  now=${EPOCHREALTIME/,/.}
  printf -v ts '%(%Y-%m-%dT%H:%M:%S)T' "${now%.*}"; printf -v z '%(%z)T' "${now%.*}"
  ts="$ts.${now#*.}000${z:0:3}:${z:3}"
  # No rename detection: a close rewrites a short item past git's 50% similarity, which would read
  # as a delete plus an add. A delete and an add of one file name are the move.
  local changes; changes=$(g diff --name-status --no-renames --diff-filter=AD "$SYNC_BASE" "$head" -- queue/ 2>/dev/null)
  while IFS=$'\t' read -r st path; do
    [ "$st" = D ] && gone[${path##*/}]=$path
  done <<<"$changes"
  while IFS=$'\t' read -r st path; do
    [ "$st" = A ] || continue
    to=$(path_state "$path") || continue
    from=$(path_state "${gone[${path##*/}]:-}") || from=''
    [ "$from" != "$to" ] || continue
    # A claim is noise in the chain record (item-claimed), so it is here too.
    act=item-moved; [ -n "$from" ] || act=item-added; [ "$from/$to" != queued/running ] || act=item-claimed
    hdr=$(g show "$head:$path" 2>/dev/null) || continue
    host=$(g log -1 --no-merges --format=%s "$SYNC_BASE..$head" -- "$path" 2>/dev/null | cut -d' ' -f1)
    line=$(jq -Rnc --arg ts "$ts" --arg to "$to" --arg from "$from" --arg host "$host" --arg act "$act" '
      [inputs | capture("^(?<k>[a-z_-]+): ?(?<v>.*)$")? | {(.k): .v}] | add // {} | . as $h
      | {ts: $ts, action: $act, from: ($h.project // ""),
         to: $to, text: ($h.title // ""), id: (($h.row // "") | sub(".*:"; "")),
         why: ("\(if $from == "" then "new" else $from end) -> \($to)" + (if ($h.status // "") != "" then " (\($h.status))" else "" end)
               + ", pulled by store-sync" + (if $host != "" then " from \($host)" else "" end)),
         by: "store-sync", stage: "queue", item: ($h.slug // ""), pr: ($h.pr // "")}
      | select(.item != "") | with_entries(select(.value != ""))' <<<"${hdr%%$'\n'---$'\n'*}") && [ -n "$line" ] && out+=("$line")
  done <<<"$changes"
  # The intake ledger (notes-cli intake_ledger.rs, intake/<host>/<day>.jsonl): each line a pull appended is a
  # peer's triage filing, joining or turning away an agent row, which reaches only that host's chain record.
  # ar-10172 was filed on razer-laptop from a coordinator's outbox line (#from/ffa8ec4e) and its coordinator
  # on the workstation slept 19h (ar-10400). A peer's line arrives after its own stamp, and coord-watch keeps
  # only lines newer than its arm, so the line takes the pull's ts; its stamp and host go in why. A dispatch step
  # reaches only its writer's record too: a coordinator off the lease holder never saw a requeue or a hold (ar-10587).
  while IFS= read -r line; do out+=("$line"); done < <(
    g diff --no-color --no-ext-diff --no-renames --no-prefix -U0 "$SYNC_BASE" "$head" -- intake/ 2>/dev/null |
      awk '/^\+\+\+ intake\/[^\/]+\/[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]\.jsonl$/ { split($2, p, "/"); host = p[2]; next }
           /^\+\+\+ / { host = ""; next }
           host != "" && /^\+\{/ { print host "\t" substr($0, 2) }' | not_held |
      jq -Rc --arg ts "$ts" 'index("\t") as $i | .[:$i] as $host | .[$i + 1:] | fromjson? // empty
        | select(type == "object")
        | .why = ((.why // "" | if . == "" then "" else . + "; " end) + "pulled by store-sync from \($host), stamped \(.ts // "-")")
        | .ts = $ts')
  [ "${#out[@]}" -gt 0 ] || return 0
  mkdir -p "$SYNC_DIR"
  printf '%s\n' "${out[@]}" >> "$feed"
  [ "$(wc -l < "$feed")" -le $((PULLED_KEEP * 2)) ] ||
    { tail -n "$PULLED_KEEP" "$feed" > "$feed.tmp" && mv -f "$feed.tmp" "$feed"; }
  return 0
}

# not_held -- stdin's "<host>\t<ledger line>" pairs, less each whose line this machine's chain record holds word for
# word. The lease holder's import (fleet-dispatch worker_records) copies a worker's record into its own, and a ledger
# line is that same line (notes-cli add_elsewhere relies on it), so feeding it too would wake each coordinator there
# twice for one worker's step. An import that comes after the pull still leaves both, each a minute or so apart.
not_held() {
  local pairs held
  pairs=$(cat)
  [ -n "$pairs" ] || return 0
  held=$(grep -Fx -f <(cut -f2- <<<"$pairs") "$PULLED_RECORD" 2>/dev/null) || held=''
  awk 'NR == FNR { h[$0] = 1; next } !(substr($0, index($0, "\t") + 1) in h)' <(printf '%s\n' "$held") - <<<"$pairs"
}

# path_state <path under queue/> -> the item's state dir: queued, running, review or done; rc 1 for
# any other path (a log, the queue's own files) or none.
path_state() {
  [[ "$1" =~ ^queue/(queued|running|review)/[^/]+\.md$ ]] && { echo "${BASH_REMATCH[1]}"; return 0; }
  [[ "$1" =~ ^queue/done/[^/]+/[^/]+\.md$ ]] && { echo "done"; return 0; }
  return 1
}
# Rust or bash: Rust: merge and renumber rules over queue item files | carried by: outbox: store-sync's merge and renumber logic in Rust | system: dispatch
