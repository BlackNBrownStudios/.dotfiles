# shellcheck shell=bash
# fleet-bench lib/board.sh: the board-cleanup report: the board subcommand, open agent rows by category per board, and its --vs table.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# board [--json] [--vs FILE] [--oldest N] -- the board-cleanup report (that skill's steps 2 and 9): per board,
# its open agent-lane rows by category (priority, doing with no live queue item, untriaged, no detail line, no
# brief, no points, no epic, older than 14 and 30 days, notes doctor findings), the fleet lines room and chain
# own (read from them, never counted here), and the oldest rows left; --vs reads an earlier --json and prints
# before against after.
cmd_board() {
  local json=0 vs='' oldest=$BOARD_OLDEST args=("$@") usage="usage: fleet-bench board [--json] [--vs FILE] [--oldest N]" now_json
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1 ;;
      --vs) [ -n "${2:-}" ] || { say "$usage"; return 2; }; vs=$2; shift ;;
      --oldest) oldest=${2:-}; shift ;;
      *) say "$usage"; return 2 ;;
    esac
    shift
  done
  case "$oldest" in ""|*[!0-9]*) say "board: --oldest is a whole number of rows"; return 2 ;; esac
  [ -z "$vs" ] || [ "$json" = 0 ] || { say "board: --vs prints the table; save a --json read without it"; return 2; }
  [ -z "$vs" ] || jq -e '.boards | arrays' "$vs" >/dev/null 2>&1 || { say "board: $vs is not a fleet-bench board --json"; return 2; }
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_board "${args[@]}"; return; }
  board_reads || return 1
  now_json=$(board_json "$oldest") || { say "board: the count failed"; return 1; }
  if [ "$json" = 1 ]; then printf '%s\n' "$now_json"
  elif [ -n "$vs" ]; then board_vs "$vs" "$now_json"
  else board_table "$oldest" <<<"$now_json"
  fi
}

# board_reads -> the sources board counts, as files in the read cache: the board feed, the live queue items'
# rows, the doctor findings per board, the room reading and line, and the two chain KPIs; 1 when the feed
# cannot be read. Every other source that fails reads null, never a clean zero, and says so on stderr.
board_reads() {
  local c=$BENCH_READ_CACHE k chain='{}' n d doc
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)' > "$c/board.feed" && [ -s "$c/board.feed" ] \
    || { say "board: the board feed cannot be read"; return 1; }
  bench_read $BENCH_ITEMS_CMD 2>/dev/null | jq -cs . > "$c/board.items" 2>/dev/null || echo null > "$c/board.items"
  # gated rows own their started rows too (row_owned, the orphan pass's rule)
  plan_gated_rows "$(cat "$c/board.feed")" | jq -cs . > "$c/board.gated"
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
    chain=$(cmd_chain --kpi "$k" --json 2>/dev/null | jq -c --argjson a "$chain" --arg k "$k" '$a + {($k): {value: .[$k]["7d"], max: .[$k].threshold}}' 2>/dev/null) \
      || { warn "board: fleet-bench chain --kpi $k failed, so it reads ?"; chain=$(jq -cn --argjson a "${chain:-{\}}" --arg k "$k" '$a + {($k): {value: null, max: null}}'); }
  done
  printf '%s\n' "$chain" > "$c/board.chain"
}

# board_json <oldest> -> the report as one JSON object, from the files board_reads wrote: {date, room, chain,
# queue_active, doctor, total, boards}, each board its counts, doctor findings and <oldest> oldest rows. A row's
# age is whole calendar days from its since to today's local date, so it reads the same in every TZ.
board_json() {
  local c=$BENCH_READ_CACHE
  jq -n --argjson t "$(now)" --argjson oldest "$1" --slurpfile f "$c/board.feed" --slurpfile i "$c/board.items" \
    --slurpfile g "$c/board.gated" --slurpfile dr "$c/board.doctor" --slurpfile room "$c/board.room" --slurpfile chain "$c/board.chain" \
    "$JQ_LIB$ROW_OWNED_JQ$ORPHAN_STARTED_JQ"'
    def day: . + "T00:00:00Z" | fromdateiso8601;
    def age($t): if (.since // "" | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}$")) then ((($t | strflocaltime("%Y-%m-%d") | day) - (.since | day)) / 86400 | floor) else null end;
    def brief: (.details // []) as $x | ($x | any(test("^goal:"))) and ($x | any(test("^check:")));
    def count(f): map(select(f)) | length;
    ($i[0]) as $items | ($dr[0]) as $doc
    | def counts: {
        rows: length,
        doing: count(.state == "doing"),
        doing_stale: (if $items == null then null else orphan_started($items; $g[0]) | length end),
        urgent: count(.priority == "urgent"), high: count(.priority == "high"), normal: count(.priority == "normal"), low: count(.priority == "low"),
        untriaged: count(.untriaged == true),
        no_detail: count((.details // []) | length == 0),
        no_brief: count(brief | not),
        no_points: count(.points == null),
        no_epic: count((.parent // "") == ""),
        over_14d: count((age($t) // 0) > 14),
        over_30d: count((age($t) // 0) > 30)};
      [$f[0].rows[] | select(.lane == "agent" and (.state == "open" or .state == "doing") and .automation != false)] as $rows
    | ($rows | group_by([.profile, .project]) | map(
        (.[0].profile + "/" + .[0].project) as $b
        | {board: $b} + counts + {doctor: (if $doc == null then null else $doc[$b] // 0 end),
           oldest: (map(select(age($t) != null)) | sort_by(.since, .id) | .[:$oldest] | map({id, age_d: age($t), text: (.text // "" | gsub(" #[^ ]+"; "") | .[:90])}))})
      | sort_by(-.rows, .board)) as $boards
    | {date: ($t | strflocaltime("%Y-%m-%d")), room: $room[0], chain: $chain[0],
       queue_active: (if $items == null then null else $items | length end),
       doctor: (if $doc == null then null else [$doc[]] | add // 0 end),
       total: ($rows | counts), boards: $boards}'
}

# board_vs <before file> <now json> -> `| metric | before | after |` over the fleet lines and the totals, then
# the rows per board; a board on one side only reads 0 on the other.
board_vs() {
  jq -rn --slurpfile b "$1" --argjson a "$2" '
    def d: if . == null then "?" else tostring end;
    $b[0] as $b
    | ["board_open", "board_days", "urgent_per_board", "stale_urgent_d", "doctor", "rows", "doing", "doing_stale", "urgent", "high", "normal", "low",
       "untriaged", "no_detail", "no_brief", "no_points", "no_epic", "over_14d", "over_30d"] as $keys
    | def pick($k): if $k == "board_open" or $k == "board_days" then .room[$k] elif $k == "urgent_per_board" or $k == "stale_urgent_d" then .chain[$k].value
        elif $k == "doctor" then .doctor else .total[$k] end;
    "board: \($b.date) against \($a.date)",
    "| metric | before | after |", "|---|---|---|",
    ($keys[] as $k | "| \($k) | \($b | pick($k) | d) | \($a | pick($k) | d) |"),
    "",
    "| board | rows before | rows after |", "|---|---|---|",
    (([$b.boards[].board, $a.boards[].board] | unique)[] as $x
      | "| \($x) | \([$b.boards[] | select(.board == $x) | .rows][0] // 0) | \([$a.boards[] | select(.board == $x) | .rows][0] // 0) |")'
}

# board_table <oldest> -> the report on stdin as text: the fleet lines, one table row per board and the total,
# then the oldest rows per board.
board_table() {
  jq -r --argjson oldest "$1" '
    def d: if . == null then "?" else tostring end;
    def cells: "\(.rows) | \(.doing) | \(.doing_stale | d) | \(.urgent) | \(.high) | \(.normal) | \(.low) | \(.untriaged) | \(.no_detail) | \(.no_brief) | \(.no_points) | \(.no_epic) | \(.over_14d) | \(.over_30d)";
    "board \(.date): \(.total.rows) open agent rows on \(.boards | length) boards",
    .room.line,
    "chain: urgent_per_board \(.chain.urgent_per_board.value | d) (max \(.chain.urgent_per_board.max | d)), stale_urgent_d \(.chain.stale_urgent_d.value | d) (max \(.chain.stale_urgent_d.max | d))",
    "queue: \(.queue_active | d) active items; doctor: \(.doctor | d) finding lines (notes doctor --projects; one line can cover many rows)",
    "",
    "| board | rows | doing | stale doing | urgent | high | normal | low | untriaged | no detail | no brief | no points | no epic | >14d | >30d | doctor lines |",
    "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|",
    (.boards[] | "| \(.board) | \(cells) | \(.doctor | d) |"),
    "| total | \(.total | cells) | \(.doctor | d) |",
    (if $oldest > 0 then "", "Left, the \($oldest) oldest rows per board:", (.boards[] | select(.oldest | length > 0) | "\(.board)", (.oldest[] | "  \(.id)  \(.age_d)d  \(.text)")) else empty end)'
}
