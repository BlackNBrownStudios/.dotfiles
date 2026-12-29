# shellcheck shell=bash
# upsert-rows.sh - the closed rows board_upsert reopens and the reason it gives a row it keeps.
# Sourced by fleet-bench, whose bench_read, bench_profile, upsert_why, KPI_BOARD and BENCH_BOARD_CMD
# it uses; split out because fleet-bench is at its file cap (shape-grow).

# upsert_closed -> "id TAB cause TAB origin" for each KPI_BOARD agent row of the active profile
# (BENCH_PROFILE, else `notes config`) with a cause marker, closed in the board feed's window
# (BENCH_BOARD_CMD, BOARD_SHIP_DAYS), newest first. Nothing when the feed cannot be read, so
# board_upsert then files a new row as it did before reopening existed. A row closed before it had a
# cause is never reopened: board_upsert finds a key's row by its cause alone (ar-9808).
upsert_closed() {
  bench_profile
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -r --arg p "$KPI_BOARD" --arg prof "$BENCH_PROFILE" '
    def tok($k): (.marker // "") | [scan("(?:^| )" + $k + ":([^ ]+)")[0]] | first // "";
    [(.done // []) | .[] | select(.project == $p and .owner == "agent" and .profile == $prof and (.id // "") != "")
      | {id, closed, cause: tok("cause"), origin: tok("origin")} | select(.cause != "")]
    | sort_by(.closed // "") | reverse | .[] | [.id, .cause, .origin] | @tsv' 2>/dev/null
}

# upsert_unreasoned -> "id TAB priority" of each open or closed agent row of KPI_BOARD (this profile)
# with a priority tag and no #why/<reason> in the board feed; nothing when the feed cannot be read.
upsert_unreasoned() {
  bench_profile
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -r --arg p "$KPI_BOARD" --arg prof "$BENCH_PROFILE" '(.rows // []) + (.done // []) | .[]
    | select(.project == $p and .owner == "agent" and .profile == $prof and (.id // "") != "")
    | select(.untriaged == false and .prio_why == null and (.priority // "") != "") | [.id, .priority] | @tsv' 2>/dev/null
}

# upsert_reason <key> <id> <upsert_unreasoned rows> -> " #why/<reason>" for a kept row that has a
# priority and no reason: the reason upsert_why gives the row's own priority, not the triage one, since
# a person may have moved it. Nothing for a row with a reason, with no id, or whose priority triage has
# no reason for (#urgent: the nightly pass judges it). The add gives its row a reason, and this gives
# one to a row filed before it did, refreshed or reopened (ar-6525).
upsert_reason() {
  local pri r
  pri=$(awk -F'\t' -v i="$2" '$1 == i { print $2; exit }' <<<"$3")
  [ -n "$pri" ] && r=$(upsert_why "$1" "#$pri") && [ -n "$r" ] || return 0
  printf ' #why/%s' "$r"
}
# Rust or bash: Rust, `src/bench/`: the entry and the top-level scripts go once every verb is native | carried by: hamster P255 | system: telemetry
