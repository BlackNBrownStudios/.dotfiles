# shellcheck shell=bash
# Sourced by fleet-bench: the rows behind the prio_default KPI. Uses its bench_read, JQ_LIB (row_source,
# epoch), JQ_EPOCH, BENCH_INGEST, BENCH_BOARD_CMD and PRIO_SAMPLE.

# prio_origins -> {ids: {<row id>: {o: its filer, t: epoch of that event or null, r: epoch of its last
# rehome or reopen}}, pass: epoch or null}. ids: the first added, filed or split event of each id in the chain event log: its
# origin, else its writer ("human" for a hand write, "session" for a session id). A row a sweep runner filed
# (inbox-triage, inbox-plan) names the runner, which carried the line in: the capture before it is not
# recorded. r: a row moved to another project lands there after the pass read that board, so it was not
# asked there (ucp-3079, ucp-3080 and ucp-3081, 2026-11-30, ar-6525; a rehome keeps the row's id). Likewise a row
# reopened after the pass started: it was closed when the pass read the board, so it was not asked (nc-133 and
# nc-32, moved back to the agent lane by an ask answer at 23:49 on 2026-11-30, ar-6525). The latest such event
# wins, whatever the record's order. A `ptask split` child has no added event of its own: the parent's split
# event names it in its why ("split -> <id>, <id>") and is its filing, by the splitter, who wrote it with no
# priority, while the child keeps the parent's since day (ar-8619 and ar-8620, split from a 2026-12-07 row at
# 09:44 on 2026-12-09, ar-6525); an inbox-list split has no id and names none. pass: the start of the last priority pass (the nightly one in practice; any --priority run writes as inbox-triage, and as inbox-priority
# before 2026-12-08), its first tag: a pass reads the board once and tags over minutes, so a row filed after its
# first tag was never asked. Tags under gap seconds apart (PRIO_PASS_GAP, default an hour; passes run a day apart) are
# one pass. null when no pass wrote a tag. The record read is the fleet lease holder's (holder_run), the one that holds
# every worker's lines: on 2026-12-11 hp-victus's own record (3022 lines to the holder's 111643) left 33 rows
# unrecorded and its table read prio_default 39 beside the holder's 0 (ar-8982). rc 1 when the record cannot be read,
# there or from here.
prio_origins() {
  # the grep runs where the record is, so only its matching lines cross; grep's 1 is no match, not a failed read. A
  # record under this machine's home goes as a path under the holder's, which may differ (the mac-mini's /Users). A
  # holder that does not answer fails the pipe only under fleet-bench's pipefail: jq alone reads no input as no pass.
  # shellcheck disable=SC2016 # the holder's shell expands these
  holder_run sh -c 'case $1 in /*) f=$1 ;; *) f=$HOME/$1 ;; esac; [ -r "$f" ] || exit 2; grep -hE "$2" "$f"; [ $? -le 1 ]' \
    prio-origins "${BENCH_INGEST#"$HOME"/}" \
    '"action":"(added|filed|rehomed|reopened|split)"|"by":"inbox-(priority|triage)"' |
    # bounded: the --argjson below is PRIO_PASS_GAP, a number of seconds
    jq -Rnc --argjson gap "${PRIO_PASS_GAP:-3600}" "$JQ_LIB"'
    reduce (inputs | fromjson? | objects) as $e ({ids: {}, tags: []};
      if $e.action == "tagged" and ($e.by == "inbox-priority" or ($e.by == "inbox-triage" and (($e.why // "") | test("(^| )[+]#(urgent|high|normal|low)( |$)")))) then
        ($e.ts | epoch) as $t | if $t != null then .tags += [$t] else . end
      elif ($e.id // "") == "" then .
      elif $e.action | IN("rehomed", "reopened") then .ids[$e.id].r = ([.ids[$e.id].r, ($e.ts | epoch)] | max)
      elif $e.action == "split" then
        reduce (($e.why // "") | scan("\\b[a-z]+-[0-9]+\\b")) as $c (.;
          if .ids[$c].o == null then .ids[$c] += {o: row_source($e | del(.origin, .text); null; 0; $c), t: ($e.ts | epoch)} else . end)
      elif ($e.action | IN("added", "filed")) and .ids[$e.id].o == null then
        .ids[$e.id] += {o: row_source($e; null; 0; $e.id), t: ($e.ts | epoch)}
      else . end)
    | .pass = (.tags | sort | reverse | reduce .[] as $t (null; if . == null or . - $t < $gap then $t else . end))
    | del(.tags)'
}

# prio_defaults -> {total, origins: [{origin, n, ids}]}: the open agent and human rows that carry no
# priority tag or no #why/<reason> (the board feed's untriaged and prio_why) and were filed before the
# last priority pass started (prio_origins), so each is one the pass missed: a row filed since then waits
# for its reason by design (the human, 2026-11-30, ask u9CnJZ, ar-6525). A row's filing time is its first
# added, filed or split event or its last rehome or reopen, the later, else the end of its since day (local time), so a hand row counts from the pass
# after the day it was written: a miss can show a day late, never be hidden. A row with neither time
# counts (null sorts before any epoch), and with no pass in the record every row counts. Grouped by that event's origin, else its writer, "human" for a hand write, "unrecorded"
# with no event, most first, ids sampled (PRIO_SAMPLE).
# Nothing and rc 1 when the board feed or the chain record cannot be read: a count without the record's filing
# times would count every row (ar-8982). Rows of a project with automation off are not counted, and nor is
# an epic: notes refuses it a priority tag (it ranks as its most urgent open row) and the priority pass
# never asks one, so no writer could clear it (287 of 820 on 2026-11-29, ar-6525).
prio_defaults() {
  local origins
  origins=$(bench_read prio_origins) || return 1
  # bounded: a numeric setting
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce --slurpfile o <(printf '%s' "$origins") --argjson k "$PRIO_SAMPLE" --arg tz "$(date +%z)" "$JQ_EPOCH"'
    $o[0] as $o | ($o.pass // null) as $pass
    | select(.rows | arrays) | [.rows[] | select(.lane | IN("agent", "human")) | select(.state | IN("open", "doing"))
        | select(.automation != false and .type != "epic" and (.untriaged == true or .prio_why == null))
        | (($o.ids // {})[.id // ""]) as $f
        | select($pass == null or (([$f.t, $f.r] | max) // (.since // "" | . + "T23:59:59" + $tz | epoch)) < $pass)
        | {id, origin: ($f.o // "unrecorded")}] as $r
    | {total: ($r | length),
       origins: ($r | group_by(.origin) | map({origin: .[0].origin, n: length, ids: (map(.id // "?") | .[0:$k])}) | sort_by(-.n))}'
}
