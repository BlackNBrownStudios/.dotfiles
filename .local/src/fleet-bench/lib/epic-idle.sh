# shellcheck shell=bash
# fleet-bench lib/epic-idle.sh: how long each open epic has sat still and what holds it: last_moved, idle_h, head and blocked_by on every epic of `fleet-bench epics`, and the epic_idle_h chain KPI over them.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# EPIC_IDLE_JQ: over epics_json's object, with $t, $items (every listed queue item), $feed (the board feed), $asks
# (idle_asks), $moves (idle_moves) and $read (true when all four were read), adds to each epic:
#   last_moved  the newest move across its rows: a row start, merge or close in the chain record, one of its items
#               starting, going to review or finishing, or the answer of an ask they wait on; null when none is seen
#   idle_h      whole hours since last_moved, else since the epic was filed or the record starts, whichever is later
#   idle_counts true when the epic is open and not landed, holds an open agent row (ready or gated) and no item runs
#               on any of its rows, and its head waits on no time still ahead (an at/ tag, a queue hold at:): the
#               epics epic_idle_h grades. A human row waits on the human by design; a time gate is a set wait.
#   head        the open agent row filed first (oldest since, then lowest number), the row blocked_by starts at
#   blocked_by  the chain from head to its terminal cause, one step a string: "after <row or item>" hops, then an
#               open ask ("ask <id>", parked or not), a hold, an item in review, the queue's own hold, a queue
#               position, a time or other gate tag, a row the human owns ("owner human"), or "no owner"; five hops
#               at most. An after/ or ask/ tag whose row closed or whose ask was answered holds nothing.
# and to the object idle_sources {items, feed, asks, moves, read}. An item's row names its project ("<p>:<id>"), so
# an after/ hop stays in the head's project and an item's after hop may leave it.
EPIC_IDLE_JQ='
  def rank: {running: 3, review: 2, queued: 1}[.state] // 0;
  def ask_open: . as $id | $asks[$id] as $a | select($a != null and ($a.status == "pending" or $a.status == "stale"))
    | "ask \($id)" + (if ($a.parked // 0) > $t then ", parked to \($a.parked | strflocaltime("%m-%d %H:%M"))" else "" end);
  def item_asks: [(.ask // empty), ((.tags // "") | split(" ")[] | select(startswith("ask:")) | ltrimstr("ask:") | split("=")[0])];
  def gates: (.tags_cased // []) | map(select(test("^(hold|ask|after|at|pr|rbw|nightly|outbox)/")));
  def since_ep: if . == null then null else (.[0:10] + "T00:00:00" | epoch) end;
  # the time an at/<date>/<hhmm> tag or a queue hold at:<date>T<hh:mm> waits for, read as UTC (hours off, never days)
  def at_ep: (capture("^at[:/](?<d>[0-9]{4}-[0-9]{2}-[0-9]{2})[T/]?(?<h>[0-9]{2})?:?(?<m>[0-9]{2})?")
    | "\(.d)T\(.h // "00"):\(.m // "00"):00" | epoch) // null;
  def id_order: (capture("-(?<n>[0-9]+)$").n | tonumber) // 0;
  ($items // []) as $items | ($feed.rows // []) as $rows | ($moves.last // {}) as $last
  | ($rows | map({key: "\(.project):\(.id)", value: .}) | from_entries) as $F
  | ($items | map(select(.state != "done"))) as $active
  | ($active | map({key: .slug, value: .}) | from_entries) as $S
  | ($items | map({key: .slug, value: .}) | from_entries) as $ALL
  | (reduce ($active[] | select((.row // "") | test(":"))) as $i ({};
       .[$i.row] = (if .[$i.row] == null or ($i | rank) > (.[$i.row] | rank) then $i else .[$i.row] end))) as $A
  | ($active | map(select(.state == "queued") | .slug)) as $Q
  # cause($k; $n) -> the steps from the row keyed <project>:<id> to what holds it, [] for a row that is not open
  | def cause($k; $n):
      $F[$k] as $r | $A[$k] as $i | ($k | split(":")[0]) as $p
      | (($r // {}) | gates) as $g
      | ($g | map(select(startswith("hold/")) | "hold " + ltrimstr("hold/"))) as $holds
      | ([($g[] | select(startswith("ask/")) | split("/")[1]), (($i // {}) | item_asks[])] | unique | map(ask_open)) as $wait
      | ($g | map(select(startswith("after/")) | ltrimstr("after/") | select($F["\($p):\(.)"] != null))) as $after
      | (($i.hold // "") | capture("^after (?<s>[^ ,]+)").s // null) as $qafter
      | if $r == null and $i == null then []
        elif $i.state == "running" then ["running \($i.slug)"]
        elif $holds != [] then $holds
        elif $i.state == "review" then ["review \($i.slug)" + (if $i.pr then " (\($i.pr))" else "" end)] + $wait
        elif $wait != [] then $wait
        elif $qafter != null then ["after \($qafter)"]
          + (($S[$qafter].row // "") as $rk | if $n > 0 and ($rk | test(":")) then cause($rk; $n - 1) else [] end)
        elif $after != [] then ["after \($after[0])"] + (if $n > 0 then cause("\($p):\($after[0])"; $n - 1) else [] end)
        elif ($i.hold // "") != "" then [$i.hold]
        elif $i.state == "queued" then ["queued \($i.slug), #\(($Q | index($i.slug)) + 1) of \($Q | length)"]
        elif ($r.owner // "agent") != "agent" then ["owner \($r.owner)"]
        elif ($g | map(select(test("^(after|ask)/") | not))) != [] then [$g | map(select(test("^(after|ask)/") | not))[0]]
        else ["no owner"] end;
  .projects |= map(.project as $p | .epics |= map(. as $e
    | ($e.rows | map(select(.state != "done") | .id)) as $open
    | ($open | map(select(($F["\($p):\(.)"].owner // "") == "agent"))) as $agent
    | [$e.items[].slug | $ALL[.] // empty] as $its
    | ([$e.rows[].id | $last["\($p):\(.)"] // empty]
       + [$its[] | (.started, .review, .finished) | epoch // empty]
       + [($its[] | item_asks[]), ($e.rows[].id | ($F["\($p):\(.)"].tags_cased // [])[] | select(startswith("ask/")) | split("/")[1])
          | $asks[.].answered // empty] | max) as $lm
    | ($agent | sort_by(($F["\($p):\(.)"].since // ""), id_order) | first) as $head
    | ([$F["\($p):\($e.id)"].since | since_ep, $moves.start] | map(select(. != null)) | max) as $from
    | . + {last_moved: $lm,
           idle_h: (if ($lm // $from) == null then null else (($t - ($lm // $from)) / 3600 | floor) end),
           idle_counts: ($e.state == "open" and ($e.step | IN("landed", "verified") | not) and $agent != []
                         and ($its | any(.state == "running") | not)),
           head: $head, blocked_by: (if $head == null then [] else cause("\($p):\($head)"; 5) end)}
    | .idle_counts = (.idle_counts and ((.blocked_by | last // "" | at_ep // 0) <= $t))))
  | . + {idle_sources: {items: ($items != []), feed: ($rows != []), asks: ($asks != null), moves: ($moves != null), read: $read}}'

# idle_asks -> every ask as {"<id>": {status, answered, parked}} (BENCH_ASKS_ALL_CMD, its TSV columns 1, 4, 9 and 27);
# nothing when it cannot be read
idle_asks() {
  local out
  # shellcheck disable=SC2086 # the command and its flags are one setting
  out=$(bench_read $BENCH_ASKS_ALL_CMD 2>/dev/null) || return 1
  jq -Rsc "$JQ_LIB"'split("\n") | map(select(. != "") | split("\t")
    | {key: .[0], value: {status: .[3], answered: (.[8] | epoch), parked: (.[26] // "" | epoch)}}) | from_entries' <<<"$out"
}

# idle_moves -> {start, last}: the epoch the chain record (as the lease holder holds it, ingest_path) starts at, and
# each row's newest start, merge or close in it (store row-last, keyed <project>:<id>); nothing when it cannot be read
idle_moves() {
  local f start
  f=$(ingest_path) && [ -r "$f" ] || return 1
  start=$(head -n 1 "$f" | jq -r "$JQ_LIB"'.ts | epoch // empty' 2>/dev/null)
  bench_store row-last --ingest "$f" --actions 'started|merged|done' | jq -c --arg s "$start" '{start: ($s | tonumber? // null), last: .}'
}

# epics_idle <now>: epics_json's object on stdin, out with each epic's idle fields (EPIC_IDLE_JQ). Its reads start
# before stdin is read, so they run beside the epics_json feeding it; under one with_reads the queue read is the one
# epics_json made. A source it cannot read leaves idle_sources.read false.
epics_idle() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads epics_idle "$@"; return; }
  local t=$1 PAR PAR_PIDS s read=true
  par_open || return 1
  par_go items epics_read_items
  par_go feed links_feed
  par_go asks idle_asks
  par_go moves idle_moves
  cat >"$PAR/ej"
  par_wait
  [ -s "$PAR/ej" ] || return 1
  for s in items feed asks moves; do [ -s "$PAR/$s" ] || { echo null >"$PAR/$s"; read=false; }; done
  # bounded: a number, flag or timestamp
  jq -c --argjson t "$t" --argjson read "$read" --slurpfile items "$PAR/items" --slurpfile feed "$PAR/feed" \
     --slurpfile asks "$PAR/asks" --slurpfile moves "$PAR/moves" \
     '$items[0] as $items | $feed[0] as $feed | $asks[0] as $asks | $moves[0] as $moves | '"$JQ_LIB$EPIC_IDLE_JQ" "$PAR/ej"
}

# epics_idle_json <now> [project] -> epics_json's object with the idle fields, both under one read cache
epics_idle_json() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads epics_idle_json "$@"; return; }
  epics_json "$1" "${2:-}" | epics_idle "$1"
}

# chain_epics <now> -> epic_idle_h=<the most idle hours of an epic idle_counts holds, 0 with none>, ? when a source
# it reads could not be read (its stderr is dropped: the ? is the signal, as for every chain source)
chain_epics() {
  local out
  out=$(epics_idle_json "$1" 2>/dev/null) && [ -n "$out" ] || { echo "epic_idle_h=?"; return 0; }
  jq -r '"epic_idle_h=" + (if .idle_sources.read then [.projects[].epics[] | select(.idle_counts) | .idle_h // 0] | max // 0 | tostring else "?" end)' <<<"$out"
}

# epics_idle_reds <bound> -> `RED epic <project>/<id>: head <row>, blocked by <steps>` for each epic idle_counts holds
# idle past <bound> hours. The line keys a red (chain_check), so it holds no hours, queue position or park date.
epics_idle_reds() {
  local out
  out=$(epics_idle_json "$(now)") || return 0
  jq -r --argjson b "$1" '.projects[] | .project as $p | .epics[] | select(.idle_counts and (.idle_h // 0) > $b)
    | "RED epic \($p)/\(.id): head \(.head), blocked by \(.blocked_by | map(sub(", .*$"; "")) | join(" -> "))"' <<<"$out"
}
