# shellcheck shell=bash
# Sourced by fleet-bench: the rows behind the prio_default KPI. Uses its bench_read, JQ_LIB (row_source,
# iso_epoch), BENCH_INGEST, BENCH_BOARD_CMD and PRIO_SAMPLE.

# prio_origins -> {ids: {<row id>: {o: its filer, t: epoch of that event or null}}, pass: epoch or null}.
# ids: the first added or filed event of each id in the ingest record: its origin, else its writer ("human"
# for a hand write, "session" for a session id). A row a sweep runner filed (inbox-triage, inbox-plan)
# names the runner, which carried the line in: the capture before it is not recorded. pass: the newest tag
# the nightly priority pass wrote (writer inbox-priority), null when it wrote none.
# rc 1 when the record cannot be read.
prio_origins() {
  [ -r "$BENCH_INGEST" ] || return 1
  { grep -hE '"action":"(added|filed)"|"by":"inbox-priority"' "$BENCH_INGEST" || :; } | jq -Rnc "$JQ_LIB"'
    def at: try (.ts | sub("\\.[0-9]+"; "") | iso_epoch) catch null;
    reduce (inputs | fromjson? | objects) as $e ({ids: {}, pass: null};
      if $e.action == "tagged" and $e.by == "inbox-priority" then
        ($e | at) as $t | if $t != null and $t > (.pass // 0) then .pass = $t else . end
      elif ($e.action | IN("added", "filed")) and ($e.id // "") != "" and (.ids | has($e.id) | not) then
        .ids[$e.id] = {o: row_source($e; null; 0; $e.id), t: ($e | at)}
      else . end)'
}

# prio_defaults -> {total, origins: [{origin, n, ids}]}: the open agent and human rows that carry no
# priority tag or no #why/<reason> (the board feed's untriaged and prio_why) and were filed before the
# nightly priority pass last ran, so each is one the pass missed: a row filed since then waits for its
# reason by design (the human, 2026-11-30, ask u9CnJZ, ar-6525). A row's filing time is its first
# added or filed event, else the end of its since day (UTC), so a hand row counts from the pass after
# the day it was written: a miss can show a day late, never be hidden. With no pass in the record every
# row counts. Grouped by that event's origin, else its writer, "human" for a hand write, "unrecorded"
# with no event, most first, ids sampled (PRIO_SAMPLE).
# Nothing and rc 1 when the board feed cannot be read; an unreadable ingest record leaves every origin
# "unrecorded" and counts every row. Rows of a project with automation off are not counted, and nor is
# an epic: notes refuses it a priority tag (it ranks as its most urgent open row) and the priority pass
# never asks one, so no writer could clear it (287 of 820 on 2026-11-29, ar-6525).
prio_defaults() {
  local origins
  origins=$(bench_read prio_origins) || origins=null
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce --argjson o "${origins:-null}" --argjson k "$PRIO_SAMPLE" '
    ($o.pass // null) as $pass
    | select(.rows | arrays) | [.rows[] | select(.lane | IN("agent", "human")) | select(.state | IN("open", "doing"))
        | select(.automation != false and .type != "epic" and (.untriaged == true or .prio_why == null))
        | (($o.ids // {})[.id // ""]) as $f
        | select($pass == null or (($f.t // (.since // "" | try (strptime("%Y-%m-%d") | mktime + 86399) catch null)) // 0) < $pass)
        | {id, origin: ($f.o // "unrecorded")}] as $r
    | {total: ($r | length),
       origins: ($r | group_by(.origin) | map({origin: .[0].origin, n: length, ids: (map(.id // "?") | .[0:$k])}) | sort_by(-.n))}'
}
