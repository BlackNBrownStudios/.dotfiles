# shellcheck shell=bash
# fleet-bench lib/board.sh: the board-cleanup report: the board subcommand and its reads; the binary counts and renders (store board-json, board-table, board-vs, board-tree in src/bench/board.rs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# board [--json] [--vs FILE] [--oldest N] | --tree -- the board-cleanup report (that skill's steps 2 and 8): per board,
# its open agent-lane rows by category (priority, doing with no live queue item, untriaged, no detail line, no
# brief, no points, no epic, older than 14 and 30 days, notes doctor findings), the fleet lines room and chain
# own (read from them, never counted here), and the oldest rows left; --vs reads an earlier --json and prints
# before against after. --tree lists every open row of both lanes instead, as epic trees (board_tree).
cmd_board() {
  local json=0 vs='' tree=0 oldest=$BOARD_OLDEST oldest_set=0 args=("$@") usage="usage: fleet-bench board [--json] [--vs FILE] [--oldest N] | --tree" now_json
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1 ;;
      --tree) tree=1 ;;
      --vs) [ -n "${2:-}" ] || { say "$usage"; return 2; }; vs=$2; shift ;;
      --oldest) oldest=${2:-}; oldest_set=1; shift ;;
      *) say "$usage"; return 2 ;;
    esac
    shift
  done
  case "$oldest" in ""|*[!0-9]*) say "board: --oldest is a whole number of rows"; return 2 ;; esac
  [ -z "$vs" ] || [ "$json" = 0 ] || { say "board: --vs prints the table; save a --json read without it"; return 2; }
  [ -z "$vs" ] || jq -e '.boards | arrays' "$vs" >/dev/null 2>&1 || { say "board: $vs is not a fleet-bench board --json"; return 2; }
  [ "$tree" = 0 ] || [ "$json$vs$oldest_set" = 00 ] || { say "board: --tree prints its own table, without --json, --vs or --oldest"; return 2; }
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_board "${args[@]}"; return; }
  if [ "$tree" = 1 ]; then board_tree; return; fi
  board_reads || return 1
  now_json=$(bench_store board-json --cache "$BENCH_READ_CACHE" --oldest "$oldest" --now "$(now)") || { say "board: the count failed"; return 1; }
  if [ "$json" = 1 ]; then printf '%s\n' "$now_json"
  elif [ -n "$vs" ]; then bench_store board-vs --before "$vs" <<<"$now_json"
  else bench_store board-table --oldest "$oldest" <<<"$now_json"
  fi
}

# board_reads -> the sources board counts, as files in the read cache: the board feed, the live queue items,
# the feed indices of the doing rows an item owns, the doctor findings per board, the room reading and line,
# and the two chain KPIs; 1 when the feed cannot be read. Every other source that fails reads null, never a
# clean zero, and says so on stderr. The binary counts them (bench_store board-json, src/bench/board.rs).
board_reads() {
  local c=$BENCH_READ_CACHE k chain='{}' n d doc
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)' > "$c/board.feed" && [ -s "$c/board.feed" ] \
    || { say "board: the board feed cannot be read"; return 1; }
  bench_read $BENCH_ITEMS_CMD 2>/dev/null | jq -cs . > "$c/board.items" 2>/dev/null || echo null > "$c/board.items"
  # gated rows own their started rows too (row_owned, the orphan pass's rule); row_owned stays in its one home
  # (plan-phases.sh), so the binary gets the owned rows' indices, null when the queue was unread
  plan_gated_rows "$(cat "$c/board.feed")" | jq -cs . > "$c/board.gated"
  jq -cn --slurpfile f "$c/board.feed" --slurpfile i "$c/board.items" --slurpfile g "$c/board.gated" "$ROW_OWNED_JQ"'
    $i[0] as $items | if $items == null then null
    else ($items + $g[0]) as $all | [$f[0].rows | to_entries[] | select(.value.state == "doing" and (.value | row_owned($all))) | .key] end' \
    > "$c/board.owned" || { echo null > "$c/board.owned"; warn "board: the owned rows cannot be read, so stale doing reads ?"; }
  # one `<profile>/<project>: <finding>` line each; a clean run is {} and a failed one null
  if doc=$(bench_read $BENCH_DOCTOR_PROJECTS_CMD 2>/dev/null); then
    jq -Rcs 'split("\n") | map(capture("^(?<k>[^/: ]+/[^: ]+): ") | .k) | group_by(.) | map({key: .[0], value: length}) | from_entries' \
      <<<"$doc" > "$c/board.doctor"
  else echo null > "$c/board.doctor"; warn "board: notes doctor --projects failed, so its findings read ?"
  fi
  read -r n d < <(board_reading)
  jq -cn --arg n "$n" --arg d "$d" --arg line "$(intake_room)" \
    '{board_open: ($n | tonumber? // null), board_days: ($d | tonumber? // null), line: $line}' > "$c/board.room"
  for k in urgent_per_board stale_urgent_d; do
    chain=$(cmd_chain --kpi "$k" --json 2>/dev/null | jq -c --slurpfile a <(printf '%s\n' "$chain") --arg k "$k" '$a[0] + {($k): {value: .[$k]["7d"], max: .[$k].threshold}}' 2>/dev/null) \
      || { warn "board: fleet-bench chain --kpi $k failed, so it reads ?"; chain=$(jq -cn --slurpfile a <(printf '%s\n' "${chain:-{\}}") --arg k "$k" '$a[0] + {($k): {value: null, max: null}}'); }
  done
  printf '%s\n' "$chain" > "$c/board.chain"
}

# board_tree -> every open or started row of both lanes (the focus lane, the daily note, is not a board) as
# markdown: per board, biggest first, each epic followed by its open rows, depth marked by "+ " in the title, and
# last the rows with no open epic, then any row no root reaches (a parent loop, or deeper than 8). A row of
# another board than its heading carries that board in brackets. who says who acts: a human-lane row is "you", with its capability key when it
# has one; an agent row is "agent", with the live queue item that works it; an epic is whoever holds its open
# rows ("agent", "you" or "agent, you"), "-" when it holds none. why is the row's #why/ reason, then #requested.
# A child sits under its epic even when the epic is on another board; a parent chain is followed 8 deep at most.
# It lists both lanes and projects with automation off, so its agent count can pass board's own rows total.
board_tree() {
  local c=$BENCH_READ_CACHE
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)' > "$c/tree.feed" && [ -s "$c/tree.feed" ] \
    || { say "board: the board feed cannot be read"; return 1; }
  bench_read $BENCH_ITEMS_CMD 2>/dev/null | jq -cs . > "$c/tree.items" 2>/dev/null || { echo '[]' > "$c/tree.items"; warn "board: the queue cannot be read, so no row names its item"; }
  bench_store board-tree --feed "$c/tree.feed" --items "$c/tree.items" --now "$(now)"
}
