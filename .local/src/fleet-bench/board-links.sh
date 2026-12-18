# shellcheck shell=bash
# board-links.sh - board_links, the rows behind the board chain KPIs. Sourced by fleet-bench, whose
# JQ_LIB, bench_read, CHAIN_DAYS and BENCH_*_CMD seams it uses; split out because fleet-bench is
# at its file cap (shape-grow).

# board_links <now> -> one object naming the rows behind the board chain KPIs, a field null when its
# source cannot be read; nothing and rc 1 when the board feed (BENCH_BOARD_CMD) cannot be read.
# Rows of a project with automation off are never counted.
#   orphans (orphan_request_rows): open rows with an id whose #of/ parent is no open row in any project
#     (`ptask` keeps another project's parent as written, so ar-2487 under agent-runtime's ar-1282 is linked) or
#     release: the feed holds the open version only, so a parent it lacks is looked up (BENCH_BOARD_IDS_CMD),
#     and one open in a later release is a link (ar-6747 under v0.3.1's ar-3439); or that a
#     done item with merge proof (the done items merged_open_rows reads) names as its subject while
#     it worked another row. The subject is agent-queue named_row's, over the title, else the task's
#     first line: its first word, or the one id in brackets that ends it (ar-5461); a first word followed by a
#     phase (`ucp-2145 P3: ...`) names one phase of that row's plan, and an epic closes on its leaves, so
#     neither is a row the item landed (ar-6522). The item that worked the row itself is
#     merged_open_rows; a merged PR reaches a row through its item. A row an active item works
#     (BENCH_ITEMS_CMD) is that item's to move, so it is no orphan of the merged one.
#   blocked (next_up_blocked): open agent rows the dispatch judge's latest verdict (BENCH_VERDICTS_CMD)
#     skipped for a split (plan: a DISPATCH_PLAN_RULES rule) over 24h ago, and that split never ran
#   urgent (stale_urgent_d): the oldest triaged #urgent agent row not yet started (open, or Next up:
#     its item queued), in whole days since it was filed; a row an #after/ or #at/ gate still holds
#     (pending in BENCH_GATE_STATE_CMD, agent-queue gate, the one evaluator) cannot start, so its age is no
#     fault and it is left out (dodginballs:db-972, #after/ a row held to #at/2026-12-19, ar-10528)
#   urgent_boards (urgent_per_board): the triaged #urgent agent rows not yet started (as urgent), counted
#     per board, most first; past the cap, urgent no longer says what starts first. Both are null when
#     the gates cannot be read, so the KPIs read ?
#   done_old (done_inline_old): closed rows past the Done window that the next sweep rolls off, aged by
#     the day the nightly sweep last had its chance at (notes-cli project_sweep::swept_day)
board_links() {
  local t=$1 feed done verdicts active lost gates later='[]'
  feed=$(bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)') || return 1
  lost=$(jq -r '[.rows[] | select(.state == "open" or .state == "doing") | .id // empty] as $ids
    | [.rows[] | select((.state == "open" or .state == "doing") and .id != null) | .parent // empty | select(IN($ids[]) | not)]
    | unique[]' <<<"$feed")
  if [ -n "$lost" ]; then
    # shellcheck disable=SC2046 # one --id per parent; ids are [a-z]+-[0-9]+
    later=$(bench_read $BENCH_BOARD_IDS_CMD $(printf -- '--id %s ' $lost) 2>/dev/null \
      | jq -ce '[.rows[] | select(.state == "open" or .state == "doing") | .id]') || later=null
  fi
  active=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null | jq -sc .) || active=null
  done=$(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$((t - (CHAIN_DAYS + 1) * 86400))" +%F)" 2>/dev/null | jq -sc .) || done=null
  verdicts=$($BENCH_VERDICTS_CMD 2>/dev/null | jq -sc .) || verdicts=null
  # exit 3 is a gate not clear, a read; the per-row grant lines (`row`) are no tag's own state
  gates=$($BENCH_GATE_STATE_CMD 2>/dev/null) || [ $? = 3 ] && gates=$(jq -sc 'map(select(.row == null) | {key: .tag, value: .state}) | from_entries' <<<"$gates") || gates=null
  # bounded: a number, flag or timestamp
  jq -c --argjson t "$t" --slurpfile d <(printf '%s' "$done") --slurpfile v <(printf '%s' "$verdicts") \
     --slurpfile a <(printf '%s' "$active") --slurpfile later <(printf '%s\n' "$later") --slurpfile g <(printf '%s\n' "$gates") "$JQ_LIB"'
    def subject: [(capture("^\\s*(?<i>[a-z]{2,4}-[0-9]+)(?!\\s+p[0-9]+:)([:\\s]|$)"; "i") | .i), (capture("[(\\[](?<i>[a-z]{2,4}-[0-9]+)[)\\]][\\s.]*$"; "i") | .i)]
      | map(ascii_downcase) | unique | if length == 1 then .[0] else null end;
    def live: .state == "open" or .state == "doing";
    def urgent_waiting($g): .owner == "agent" and .priority == "urgent" and .untriaged != true and (.state == "open" or .section == "next")
      and ((.tags // []) | any(.[]; test("^(after|at)/") and $g[.] == "pending") | not);
    $d[0] as $d | $v[0] as $v | $g[0] as $g | ($a[0] | if . == null then null else map(rowkey | strings) | INDEX(.) end) as $worked
    | [.rows[] | select(.id != null and live)] as $live
    | ($live | group_by(.id) | map({key: .[0].id, value: .}) | from_entries) as $byid
    | [.rows[] | select(.automation != false)] as $rows
    | {orphans: (if $d == null or $worked == null or $later[0] == null then null else
         [($rows[] | select(.id != null and live and .parent != null and $byid[.parent] == null and (.parent | IN($later[0][]) | not))
             | {project, id, why: "its parent \(.parent) is closed"}),
          ($d[] | select((.merged // "") != "")
             | ((.title | select(. != "")) // (.task // "" | split("\n")[0]) // "" | subject) as $s | select($s != null) | $byid[$s][]? as $o
             | select($o.automation != false and $o.type != "epic" and ([rowkey | strings] | index(["\($o.project):\($s)"]) == null)
                      and $worked["\($o.project):\($s)"] == null)
             | {project: $o.project, id: $s, why: "\(.slug) landed it"})]
         | unique_by([.project, .id]) end),
       blocked: (if $v == null then null else
         ($v | map(select(.owner == "agent" and .plan == true))
              | map({key: "\(.project)\t\(.key)", value: .}) | from_entries) as $by
         | [$rows[] | select(.owner == "agent" and .state == "open" and .id != null)
             | $by["\(.project)\t\(.id)"] as $x | select($x != null)
             | ($x.at | epoch) as $at | select($at != null and $at < $t - 86400)
             | {project, id, rule: $x.rule, at: $x.at}] end),
       urgent: (if $g == null then null else [$rows[] | select(urgent_waiting($g) and ((.since // "") | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}$")))
         | {project, id, since, days: (($t - (.since + "T00:00:00Z" | fromdate)) / 86400 | floor)}] | sort_by(-.days) | first end),
       urgent_boards: (if $g == null then null else [$rows[] | select(urgent_waiting($g))] | group_by(.project) | map({project: .[0].project, n: length}) | sort_by(-.n) end),
       done_old: (.projects // null | if . == null then null
         else map(select(.automation != false) | .done_old) | if any(. == null) then null else add // 0 end end)}' <<<"$feed"
}
