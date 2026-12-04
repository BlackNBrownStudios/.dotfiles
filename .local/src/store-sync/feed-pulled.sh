# shellcheck shell=bash
# store-sync's pull feed, sourced by .local/bin/store-sync before a sync, whose helpers (g) and state
# (STORE_NAME, SYNC_BASE, SYNC_DIR) it uses.

# feed_pulled -- one chain-shaped line in PULLED_FEED for each queue item a pull brought into a new state
# (added, or moved to another state dir), so a reader on any machine sees what peers did to an item.
# The chain record (notes ingest.jsonl) is each machine's own, and only the lease holder imports the
# workers' lines (fleet-dispatch record), so a coordinator on another machine slept five hours through
# a close made on razer-laptop (2026-12-03, hc-1467, ar-7518). The feed is this store's local output,
# never the chain record, which the import and fleet-bench count. SYNC_BASE as in wake_on_pull, so a
# line is only what came in. The line's ts is the pull's, in the record's local form, so a reader's
# cursor compares it with this machine's clock only. Reader: coord-watch.
PULLED_FEED="$SYNC_DIR/pulled.jsonl"
PULLED_KEEP=2000   # lines kept: weeks of the fleet's moves; trimmed once the feed is twice this
feed_pulled() {
  [ "$STORE_NAME" = agent ] && [ -n "${SYNC_BASE:-}" ] || return 0
  local head st old new from to ts z host hdr line out=()
  head=$(g rev-parse HEAD 2>/dev/null) && [ "$head" != "$SYNC_BASE" ] || return 0
  # strftime through printf, since BSD date (the mac-mini) has no %N or %:z.
  printf -v ts '%(%Y-%m-%dT%H:%M:%S)T' -1; printf -v z '%(%z)T' -1
  ts="$ts.000000000${z:0:3}:${z:3}"
  while IFS=$'\t' read -r st old new; do
    [ -n "$new" ] || { new=$old; old=; }
    to=$(path_state "$new") || continue
    from=$(path_state "$old") || from=''
    [ "$from" != "$to" ] || continue
    hdr=$(g show "$head:$new" 2>/dev/null) || continue
    host=$(g log -1 --no-merges --format=%s "$SYNC_BASE..$head" -- "$new" 2>/dev/null | cut -d' ' -f1)
    line=$(jq -Rnc --arg ts "$ts" --arg to "$to" --arg from "$from" --arg host "$host" --arg st "${st:0:1}" '
      [inputs | capture("^(?<k>[a-z_]+): ?(?<v>.*)$")? | {(.k): .v}] | add // {} | . as $h
      | {ts: $ts, action: (if $st == "A" then "item-added" else "item-moved" end), from: ($h.project // ""),
         to: $to, text: ($h.title // ""), id: (($h.row // "") | sub(".*:"; "")),
         why: ("\(if $from == "" then "new" else $from end) -> \($to)" + (if ($h.status // "") != "" then " (\($h.status))" else "" end)
               + ", pulled by store-sync" + (if $host != "" then " from \($host)" else "" end)),
         by: "store-sync", stage: "queue", item: ($h.slug // ""), pr: ($h.pr // "")}
      | select(.item != "") | with_entries(select(.value != ""))' <<<"${hdr%%$'\n'---$'\n'*}") && [ -n "$line" ] && out+=("$line")
  done < <(g diff --name-status -M --diff-filter=AR "$SYNC_BASE" "$head" -- queue/ 2>/dev/null)
  [ "${#out[@]}" -gt 0 ] || return 0
  mkdir -p "$SYNC_DIR"
  printf '%s\n' "${out[@]}" >> "$PULLED_FEED"
  [ "$(wc -l < "$PULLED_FEED")" -le $((PULLED_KEEP * 2)) ] ||
    { tail -n "$PULLED_KEEP" "$PULLED_FEED" > "$PULLED_FEED.tmp" && mv -f "$PULLED_FEED.tmp" "$PULLED_FEED"; }
  return 0
}

# path_state <path under queue/> -> the item's state dir: queued, running, waiting, review or done; rc 1 for
# any other path (a log, the queue's own files) or none.
path_state() {
  [[ "$1" =~ ^queue/(queued|running|waiting|review)/[^/]+\.md$ ]] && { echo "${BASH_REMATCH[1]}"; return 0; }
  [[ "$1" =~ ^queue/done/[^/]+/[^/]+\.md$ ]] && { echo "done"; return 0; }
  return 1
}
